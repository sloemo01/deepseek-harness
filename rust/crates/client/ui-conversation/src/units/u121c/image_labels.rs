//! Attachment error and limit copy owned by the conversation input flow.

use dsh_attachment_attachment::units::u009a::ImageAttachmentLimits;

use crate::units::u117a::l10n;

/// Byte count as user-facing megabytes (`10MB`, `2.5MB`).
pub fn image_size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb.fract() == 0.0 {
        format!("{}MB", mb as u64)
    } else {
        format!("{mb:.1}MB")
    }
}

fn call(
    translate: &impl Fn(&str, &[(&str, String)]) -> String,
    key: &str,
    args: &[(&str, String)],
) -> String {
    translate(key, args)
}

/// Product copy for a host attachment rejection.
///
/// `translate` is the conversation-namespace localization seat. It receives the
/// exact oracle keys and interpolation arguments; the built-in `*_for_language`
/// adapter binds the ported dictionaries.
pub fn attachment_error_text(
    translate: impl Fn(&str, &[(&str, String)]) -> String,
    reason: &str,
    limits: Option<&ImageAttachmentLimits>,
) -> String {
    match reason {
        "MODEL_DOES_NOT_SUPPORT_IMAGES" => return call(&translate, "image.modelUnsupported", &[]),
        "FILE_NOT_STAGED" => return call(&translate, "file.notStaged", &[]),
        "IMAGE_TOO_MANY_PIXELS" => return call(&translate, "image.tooManyPixels", &[]),
        "IMAGE_DIMENSION_TOO_LARGE" => {
            if let Some(limits) = limits {
                return call(
                    &translate,
                    "image.dimensionTooLarge",
                    &[("size", limits.max_image_dimension.to_string())],
                );
            }
        }
        "INVALID_IMAGE" | "IMAGE_TYPE_MISMATCH" => {
            return call(&translate, "image.unsupportedType", &[]);
        }
        "TOO_MANY_IMAGES" => {
            if let Some(limits) = limits {
                return call(
                    &translate,
                    "image.tooMany",
                    &[("count", limits.max_images_per_message.to_string())],
                );
            }
        }
        "IMAGE_TOO_LARGE" => {
            if let Some(limits) = limits {
                return call(
                    &translate,
                    "image.fileTooLarge",
                    &[("size", image_size_text(limits.max_image_bytes))],
                );
            }
        }
        "IMAGES_TOO_LARGE" => {
            if let Some(limits) = limits {
                return call(
                    &translate,
                    "image.totalTooLarge",
                    &[("size", image_size_text(limits.max_message_image_bytes))],
                );
            }
        }
        _ => {}
    }
    call(
        &translate,
        "image.sendFailed",
        &[("reason", reason.to_owned())],
    )
}

/// Bind the ported conversation dictionaries to [`attachment_error_text`].
pub fn attachment_error_text_for_language(
    language: &str,
    reason: &str,
    limits: Option<&ImageAttachmentLimits>,
) -> String {
    attachment_error_text(
        |key, args| {
            let owned: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
            l10n::t(language, key, &owned)
        },
        reason,
        limits,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_attachment_attachment::units::u009a::ImageMediaType;

    fn limits() -> ImageAttachmentLimits {
        ImageAttachmentLimits {
            max_image_bytes: 5 * 1024 * 1024,
            max_images_per_message: 20,
            max_message_image_bytes: 100 * 1024 * 1024,
            max_image_pixels: 40_000_000,
            max_image_dimension: 2000,
            media_types: vec![ImageMediaType::Png],
        }
    }

    #[test]
    fn size_text_uses_integer_or_one_decimal_mb() {
        assert_eq!(image_size_text(10 * 1024 * 1024), "10MB");
        assert_eq!(image_size_text((2.5 * 1024.0 * 1024.0) as u64), "2.5MB");
    }

    #[test]
    fn oracle_copy_is_interpolated() {
        let l = limits();
        assert_eq!(
            attachment_error_text_for_language("zh", "TOO_MANY_IMAGES", Some(&l)),
            "一条消息最多添加 20 张图片"
        );
        assert_eq!(
            attachment_error_text_for_language("zh", "IMAGE_TOO_LARGE", Some(&l)),
            "单张图片不能超过 5MB"
        );
        assert_eq!(
            attachment_error_text_for_language("zh", "IMAGES_TOO_LARGE", Some(&l)),
            "图片总大小超过 100MB，请移除部分图片"
        );
        assert_eq!(
            attachment_error_text_for_language("zh", "IMAGE_DIMENSION_TOO_LARGE", Some(&l)),
            "图片宽高不能超过 2000px，请缩小后重试"
        );
        assert_eq!(
            attachment_error_text_for_language("en", "TOO_MANY_IMAGES", Some(&l)),
            "A message can include up to 20 images"
        );
    }

    #[test]
    fn missing_limits_and_unknown_reasons_fold_to_send_failed() {
        assert_eq!(
            attachment_error_text_for_language("zh", "TOO_MANY_IMAGES", None),
            "图片发送失败（TOO_MANY_IMAGES），请重新添加图片后再试"
        );
        assert_eq!(
            attachment_error_text_for_language("zh", "INVALID_IMAGE_BASE64", None),
            "图片发送失败（INVALID_IMAGE_BASE64），请重新添加图片后再试"
        );
    }
}
