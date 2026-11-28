//! Read only bounded, regular output files created inside a private task directory.

use std::path::Path;

use dsh_prelude::tokio::fs;
use dsh_prelude::tokio::io::AsyncReadExt;

use crate::units::u037a::cancel::CancellationToken;
use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

fn invalid_output(message: &'static str) -> OfficeKitError {
    OfficeKitError::new(OfficeKitErrorCode::InvalidOutput, message)
}

fn too_large() -> OfficeKitError {
    OfficeKitError::new(
        OfficeKitErrorCode::OutputTooLarge,
        "The converter output exceeds its byte limit.",
    )
}

async fn open_no_follow(path: &Path) -> Result<fs::File, OfficeKitError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        let mut options = std::fs::OpenOptions::new();
        #[cfg(target_os = "macos")]
        const O_NOFOLLOW: i32 = 0x0000_0100;
        #[cfg(target_os = "linux")]
        const O_NOFOLLOW: i32 = 0x0002_0000;
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        const O_NOFOLLOW: i32 = 0;
        options.read(true).custom_flags(O_NOFOLLOW);
        let file = options.open(path).map_err(|error| {
            OfficeKitError::with_cause(
                OfficeKitErrorCode::InvalidOutput,
                "The converter output could not be read.",
                error,
            )
        })?;
        Ok(fs::File::from_std(file))
    }
    #[cfg(not(unix))]
    {
        fs::File::open(path).await.map_err(|error| {
            OfficeKitError::with_cause(
                OfficeKitErrorCode::InvalidOutput,
                "The converter output could not be read.",
                error,
            )
        })
    }
}

/// Refuse missing, link-shaped, oversized, and truncated output.
///
/// `limit` is inclusive. The returned bytes are independent of the scratch file.
pub async fn read_output(
    path: impl AsRef<Path>,
    limit: u64,
    signal: CancellationToken,
) -> Result<Vec<u8>, OfficeKitError> {
    signal.throw_if_cancelled()?;
    let path = path.as_ref();
    let entry = fs::symlink_metadata(path).await.map_err(|error| {
        OfficeKitError::with_cause(
            OfficeKitErrorCode::InvalidOutput,
            "The converter output could not be read.",
            error,
        )
    })?;
    if !entry.file_type().is_file() || entry.file_type().is_symlink() {
        return Err(invalid_output(
            "The converter output is not a regular file.",
        ));
    }
    let mut file = open_no_follow(path).await?;
    let info = file.metadata().await.map_err(|error| {
        OfficeKitError::with_cause(
            OfficeKitErrorCode::InvalidOutput,
            "The converter output could not be read.",
            error,
        )
    })?;
    if !info.is_file() {
        return Err(invalid_output(
            "The converter output is not a regular file.",
        ));
    }
    if info.len() > limit {
        return Err(too_large());
    }
    let capacity = usize::try_from(info.len())
        .ok()
        .and_then(|size| size.checked_add(1))
        .ok_or_else(|| invalid_output("The converter output is too large to read."))?;
    let mut bytes = vec![0; capacity];
    let mut length = 0usize;
    while length < bytes.len() {
        signal.throw_if_cancelled()?;
        let read = file.read(&mut bytes[length..]).await.map_err(|error| {
            OfficeKitError::with_cause(
                OfficeKitErrorCode::InvalidOutput,
                "The converter output could not be read.",
                error,
            )
        })?;
        if read == 0 {
            break;
        }
        length += read;
    }
    signal.throw_if_cancelled()?;
    if length as u64 > limit {
        return Err(too_large());
    }
    if length as u64 != info.len() {
        return Err(invalid_output(
            "The converter output changed while it was read.",
        ));
    }
    bytes.truncate(length);
    Ok(bytes)
}

fn valid_pdf_header(pdf: &[u8]) -> bool {
    pdf.len() >= 8
        && pdf.starts_with(b"%PDF-")
        && pdf[5].is_ascii_digit()
        && pdf[6] == b'.'
        && pdf[7].is_ascii_digit()
}

fn valid_pdf_eof(pdf: &[u8]) -> bool {
    let start = pdf.len().saturating_sub(1024);
    let mut end = pdf.len();
    // Node's ASCII string conversion never fails on binary document bytes. Only the ASCII EOF
    // marker and trailing ASCII whitespace affect this validation.
    while end > start
        && matches!(
            pdf[end - 1],
            b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r' | b' '
        )
    {
        end -= 1;
    }
    pdf[start..end].ends_with(b"%%EOF")
}

/// Refuse missing, link-shaped, oversized, truncated, and non-PDF output.
pub async fn read_pdf(
    path: impl AsRef<Path>,
    limit: u64,
    signal: CancellationToken,
) -> Result<Vec<u8>, OfficeKitError> {
    let pdf = read_output(path, limit, signal).await?;
    if !valid_pdf_header(&pdf) || !valid_pdf_eof(&pdf) {
        return Err(invalid_output(
            "The converter did not produce a complete PDF.",
        ));
    }
    Ok(pdf)
}

/// Refuse missing, link-shaped, oversized, and non-PNG image output.
pub async fn read_png(
    path: impl AsRef<Path>,
    limit: u64,
    signal: CancellationToken,
) -> Result<Vec<u8>, OfficeKitError> {
    let png = read_output(path, limit, signal).await?;
    if !png.starts_with(&PNG_SIGNATURE) {
        return Err(invalid_output("The converter did not produce a PNG image."));
    }
    Ok(png)
}

#[cfg(test)]
mod tests {
    use dsh_prelude::tokio::fs;

    use super::{read_output, read_pdf, read_png};
    use crate::units::u037a::cancel::CancellationToken;
    use crate::units::u037a::errors::OfficeKitErrorCode;

    #[test]
    fn output_reader_enforces_type_size_and_signatures() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let root = std::env::temp_dir().join(format!(
                    "office-kit-output-test-{}",
                    dsh_prelude::uuid::Uuid::new_v4()
                ));
                fs::create_dir_all(&root).await.unwrap();
                let output = root.join("out.bin");
                fs::write(&output, b"abc").await.unwrap();
                assert_eq!(
                    read_output(&output, 3, CancellationToken::new())
                        .await
                        .unwrap(),
                    b"abc"
                );
                assert_eq!(
                    read_output(&output, 2, CancellationToken::new())
                        .await
                        .unwrap_err()
                        .code(),
                    OfficeKitErrorCode::OutputTooLarge
                );

                fs::write(&output, b"%PDF-1.7\nbody\n%%EOF\n")
                    .await
                    .unwrap();
                assert!(
                    read_pdf(&output, 100, CancellationToken::new())
                        .await
                        .is_ok()
                );
                fs::write(&output, b"%PDF-1.7\n\xffbinary\n%%EOF")
                    .await
                    .unwrap();
                assert!(
                    read_pdf(&output, 100, CancellationToken::new())
                        .await
                        .is_ok()
                );
                fs::write(&output, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
                    .await
                    .unwrap();
                assert!(
                    read_png(&output, 100, CancellationToken::new())
                        .await
                        .is_ok()
                );
                fs::remove_dir_all(&root).await.unwrap();
            });
    }
}
