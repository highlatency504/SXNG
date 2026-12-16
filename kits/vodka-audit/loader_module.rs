#[cfg(test)]
mod sxng_audit_hypothesis {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    #[test]
    fn loaded_destination_blocks_replacement_and_leaves_stage_file() {
        let dir = std::env::temp_dir().join(format!("sxng-audit-loader-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let image = dir.join("fixture.dll");
        fs::write(&image, b"old prepared bytes").unwrap();

        // Simulates a reader which shares read access but not deletion.
        let reader = fs::OpenOptions::new().read(true).share_mode(1).open(&image).unwrap();
        let error = write_if_changed(&image, b"new prepared bytes").unwrap_err();
        assert_eq!(fs::read(&image).unwrap(), b"old prepared bytes");
        assert_eq!(fs::read(image.with_extension("tmp")).unwrap(), b"new prepared bytes");
        println!("Actual VODKA loader: publication fails with a Windows sharing conflict and leaves the staged file: {error:#}");

        drop(reader);
        write_if_changed(&image, b"new prepared bytes").unwrap();
        assert_eq!(fs::read(&image).unwrap(), b"new prepared bytes");
        assert!(!image.with_extension("tmp").exists());
    }
}
