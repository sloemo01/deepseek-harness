pub mod u020b;
pub mod u020c;

#[cfg(test)]
mod tests {
    /// Static guard against duplicate production service implementations:
    /// `u020b` is the sole public `JsonlSessionPersistence` implementation in
    /// this crate. Migration residue that rewrites complete logs in place
    /// (the removed `u020a`) must never re-enter as a second production unit.
    #[test]
    fn u020b_is_the_sole_production_service_implementation() {
        let units_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/units");
        let mut implementors = Vec::new();
        for entry in std::fs::read_dir(&units_dir).expect("units directory readable") {
            let entry = entry.expect("units entry readable");
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let mut sources = Vec::new();
            collect_rs_files(&path, &mut sources);
            let mut implements_service = false;
            for source in sources {
                let text = std::fs::read_to_string(&source).expect("unit source readable");
                if text.contains("impl SessionPersistence for") {
                    implements_service = true;
                }
            }
            if implements_service {
                implementors.push(name);
            }
        }
        implementors.sort();
        assert_eq!(
            implementors,
            vec!["u020b".to_owned()],
            "exactly one production SessionPersistence implementation may exist; \
             historical migration residue must be quarantined outside production units"
        );
    }

    fn collect_rs_files(dir: &std::path::Path, output: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("unit directory readable") {
            let entry = entry.expect("unit entry readable");
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, output);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                output.push(path);
            }
        }
    }
}
