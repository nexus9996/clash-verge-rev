mod error;

pub use error::ArchiveError;

use std::{
    io::{self, Read, Seek, Write},
    path::{Component, Path},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub struct BackupWriter<W: Write + Seek> {
    zip: ZipWriter<W>,
    options: SimpleFileOptions,
}

impl<W: Write + Seek> BackupWriter<W> {
    pub fn new(target: W) -> Result<Self, ArchiveError> {
        let mut zip = ZipWriter::new(target);
        zip.add_directory("profiles/", SimpleFileOptions::default())?;
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        Ok(Self { zip, options })
    }

    pub fn start_profile<'a>(&'a mut self, filename: &str) -> Result<impl Write + use<'a, W>, ArchiveError> {
        self.start_file(&format!("profiles/{filename}"))
    }

    pub fn start_file<'a>(&'a mut self, name: &str) -> Result<impl Write + use<'a, W>, ArchiveError> {
        self.zip.start_file_with_options(self.options.name(name.as_bytes()))?;
        Ok(&mut self.zip)
    }

    pub fn finish(self) -> Result<W, ArchiveError> {
        Ok(self.zip.finish()?)
    }
}

pub struct ValidatedBackup<R: Read + Seek> {
    zip: ZipArchive<R>,
}

impl<R: Read + Seek> ValidatedBackup<R> {
    pub fn open(
        source: R,
        reserved_names: &[&str],
        allowed_files: &[&str],
        allowed_directories: &[&str],
    ) -> Result<Self, ArchiveError> {
        let mut zip = ZipArchive::new(source)?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            if entry.is_symlink() {
                return Err(ArchiveError::Symlink);
            }
            let path = entry.enclosed_name().ok_or(ArchiveError::InvalidPath)?;
            let components: Vec<_> = path.components().collect();
            for component in &components {
                let Component::Normal(name) = component else {
                    continue;
                };
                let name = name.to_string_lossy();
                if reserved_names
                    .iter()
                    .any(|reserved| name.eq_ignore_ascii_case(reserved))
                {
                    return Err(ArchiveError::ReservedEntry);
                }
            }
            let allowed = match components.as_slice() {
                [Component::Normal(name)] if entry.is_dir() => {
                    let name = name.to_string_lossy();
                    allowed_directories.contains(&name.as_ref())
                }
                [Component::Normal(name)] if !entry.is_dir() => {
                    let name = name.to_string_lossy();
                    allowed_files.contains(&name.as_ref())
                }
                [Component::Normal(directory), Component::Normal(_)] if !entry.is_dir() => {
                    let directory = directory.to_string_lossy();
                    allowed_directories.contains(&directory.as_ref())
                }
                _ => false,
            };
            if !allowed {
                return Err(ArchiveError::InvalidEntry);
            }
            io::copy(&mut entry, &mut io::sink())?;
        }
        Ok(Self { zip })
    }

    pub fn extract_to(mut self, destination: &Path) -> Result<(), ArchiveError> {
        self.zip.extract(destination)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn writes_and_validates_the_backup_layout() -> Result<(), ArchiveError> {
        let mut writer = BackupWriter::new(Cursor::new(Vec::new()))?;
        writer.start_profile("example.yaml")?.write_all(b"proxies: []\n")?;
        writer.start_file("profiles.yaml")?.write_all(b"items: []\n")?;
        let source = writer.finish()?;

        let mut zip = ZipArchive::new(source.clone())?;
        assert_eq!(zip.len(), 3);
        assert_eq!(zip.by_index(0)?.name()?, "profiles/");
        let profile_time = {
            let mut entry = zip.by_index(1)?;
            assert_eq!(entry.name()?, "profiles/example.yaml");
            assert_eq!(entry.compression(), CompressionMethod::Deflated);
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents)?;
            assert_eq!(contents, b"proxies: []\n");
            entry.last_modified()
        };
        let index = zip.by_index(2)?;
        assert_eq!(index.name()?, "profiles.yaml");
        assert_eq!(index.last_modified(), profile_time);
        ValidatedBackup::open(
            source,
            &[".profile-refresh", ".profile-refresh.lock"],
            &["profiles.yaml"],
            &["profiles"],
        )?;
        Ok(())
    }

    #[test]
    fn rejects_entries_outside_the_allowed_layout() -> Result<(), ArchiveError> {
        let mut writer = BackupWriter::new(Cursor::new(Vec::new()))?;
        writer.start_file("outside.txt")?.write_all(b"data")?;
        let source = writer.finish()?;
        assert!(matches!(
            ValidatedBackup::open(source, &[], &["profiles.yaml"], &["profiles"]),
            Err(ArchiveError::InvalidEntry)
        ));

        let mut writer = BackupWriter::new(Cursor::new(Vec::new()))?;
        writer.start_profile("nested/file.yaml")?.write_all(b"data")?;
        let source = writer.finish()?;
        assert!(matches!(
            ValidatedBackup::open(source, &[], &["profiles.yaml"], &["profiles"]),
            Err(ArchiveError::InvalidEntry)
        ));
        Ok(())
    }
}
