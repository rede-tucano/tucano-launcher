use super::runner::Instance;
use crate::infrastructure::store::temporary;
use std::{
    fs,
    io::{self, ErrorKind, Write},
};

impl Instance {
    pub(super) fn initialize_options(&self) -> io::Result<()> {
        // Instance mantém os três diretórios fixados até o fim da execução.
        let path = self.dir.join("options.txt");
        let exists = || match fs::symlink_metadata(&path) {
            Ok(meta) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        return Err(ErrorKind::PermissionDenied.into());
                    }
                }
                if !meta.is_file() {
                    return Err(ErrorKind::InvalidData.into());
                }
                Ok(true)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        };
        if exists()? {
            return Ok(());
        }
        let mut file = temporary(&self.dir, "options.txt")?;
        file.write_all(b"onboardAccessibility:false\nlang:pt_br\n")?;
        file.as_file().sync_all()?;
        match file.persist_noclobber(&path) {
            Ok(_) => Ok(()),
            Err(err) if err.error.kind() == ErrorKind::AlreadyExists && exists()? => Ok(()),
            Err(err) => Err(err.error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_initial_options() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let instance = Instance::open(root.path()).map_err(|_| anyhow::anyhow!("instância"))?;
        instance.initialize_options()?;
        assert_eq!(
            fs::read(instance.dir.join("options.txt"))?,
            b"onboardAccessibility:false\nlang:pt_br\n"
        );
        Ok(())
    }

    #[test]
    fn preserves_player_options() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let instance = Instance::open(root.path()).map_err(|_| anyhow::anyhow!("instância"))?;
        let path = instance.dir.join("options.txt");
        let custom = b"lang:en_us\r\nonboardAccessibility:true\r\nfov:0.5\r\n";
        fs::write(&path, custom)?;
        instance.initialize_options()?;
        assert_eq!(fs::read(path)?, custom);
        Ok(())
    }

    #[test]
    fn rejects_directory_as_options() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let instance = Instance::open(root.path()).map_err(|_| anyhow::anyhow!("instância"))?;
        fs::create_dir(instance.dir.join("options.txt"))?;
        assert!(instance.initialize_options().is_err());
        Ok(())
    }
}
