use super::*;
use std::{
    fs::Permissions,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;

impl RootedProjectStore {
    /// O(root path length). Confirm the host-selected name still refers to the pinned root.
    pub(crate) fn checked_root_path(&self) -> io::Result<&Path> {
        let root = self.root.metadata()?;
        let path = std::fs::symlink_metadata(&self.root_path)?;
        if !path.is_dir() || (root.dev(), root.ino()) != (path.dev(), path.ino()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "project root changed",
            ));
        }
        Ok(&self.root_path)
    }

    pub(crate) fn render_scratch(&self) -> io::Result<tempfile::TempDir> {
        tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(self.checked_root_path()?)
    }

    /// O(path bytes + encoded data). The export worker verifies the hashes in
    /// the renderer. Copies are checked for cancellation one chunk at a time.
    pub(crate) fn stage_render_assets(
        &self,
        assets: &[BundleAsset],
        directory: &Path,
        check_cancel: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut remaining = MAX_INPUT_BYTES;
        for asset in assets {
            check_cancel()?;
            let (parent, name) = self.parent(&asset.source)?;
            let input = open_regular(&parent, name, OFlags::RDONLY)?;
            let output = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(directory.join(&asset.sha256))?;
            let copied = copy(input, output, remaining, &check_cancel)?;
            remaining -= copied;
        }
        Ok(())
    }

    /// O(path bytes + output bytes). All renderer outputs become visible under
    /// the final name in one directory rename.
    pub(crate) fn publish_render(
        &self,
        path: &str,
        output: &Path,
        check_cancel: impl Fn() -> io::Result<()>,
        commit: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        bundle::checkpoint_path(path)?;
        let (parent, name) = self.parent(path)?;
        let staged = bundle::StagedDirectory::new(&parent)?;
        for entry in std::fs::read_dir(output)? {
            check_cancel()?;
            let entry = entry?;
            let file_name = entry.file_name();
            let component = file_name.to_str().filter(|file| {
                (file.ends_with(".wav") || file.ends_with(".wav.json")) && !file.starts_with('.')
            });
            let Some(component) = component else { continue };
            let source = File::open(entry.path())?;
            let target: File = openat(
                &staged.dir,
                component,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            )?
            .into();
            copy(source, target.try_clone()?, u64::MAX - 1, &check_cancel)?;
            target.sync_all()?;
        }
        staged.dir.sync_all()?;
        commit()?;
        staged.publish(name)
    }
}

fn copy(
    input: File,
    mut output: File,
    limit: u64,
    check_cancel: &impl Fn() -> io::Result<()>,
) -> io::Result<u64> {
    if input.metadata()?.len() > limit {
        return Err(oversized());
    }
    let mut input = input.take(limit + 1);
    let mut bytes = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        check_cancel()?;
        let count = input.read(&mut buffer)?;
        if count == 0 {
            return Ok(bytes);
        }
        bytes += count as u64;
        if bytes > limit {
            return Err(oversized());
        }
        output.write_all(&buffer[..count])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_stage_is_inside_the_project_and_owner_only() {
        let root = tempfile::tempdir().unwrap();
        let projects = RootedProjectStore::new(root.path()).unwrap();
        let temp = projects.render_scratch().unwrap();
        assert_eq!(temp.path().parent(), Some(root.path()));
        assert_eq!(temp.path().metadata().unwrap().mode() & 0o777, 0o700);
    }
}
