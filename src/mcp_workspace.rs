use std::ffi::OsString;
use std::fs::{self, File, ReadDir};
use std::io;
use std::path::{Component, Path, PathBuf};

/// A workspace root pinned to an open directory handle for the server lifetime.
pub struct WorkspaceRoot {
    canonical_path: PathBuf,
    #[cfg(unix)]
    directory: File,
}

impl WorkspaceRoot {
    pub fn open(path: &Path) -> io::Result<Self> {
        let canonical_path = path.canonicalize()?;
        #[cfg(unix)]
        let directory = open_absolute_directory(&canonical_path)?;
        #[cfg(not(unix))]
        if !canonical_path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "workspace must be a directory",
            ));
        }
        #[cfg(unix)]
        if !directory.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "workspace must be a directory",
            ));
        }
        Ok(Self {
            canonical_path,
            #[cfg(unix)]
            directory,
        })
    }

    pub fn path(&self) -> &Path {
        &self.canonical_path
    }

    pub fn read_dir(&self, relative: &str) -> Result<ReadDir, String> {
        let components = relative_components(relative)?;
        #[cfg(unix)]
        {
            let directory = self
                .open_directory_components(&components)
                .map_err(|error| {
                    describe_open_error("could not open workspace directory", error)
                })?;
            let path = directory_handle_path(&directory);
            fs::read_dir(path).map_err(|error| format!("could not list directory: {error}"))
        }
        #[cfg(not(unix))]
        {
            let path = self.checked_path(&components)?;
            fs::read_dir(path).map_err(|error| format!("could not list directory: {error}"))
        }
    }

    pub fn open_file(&self, relative: &str) -> Result<File, String> {
        let components = relative_components(relative)?;
        if components.is_empty() {
            return Err("read_file requires a non-empty file path".into());
        }
        #[cfg(unix)]
        let file = self
            .open_file_components(&components)
            .map_err(|error| describe_open_error("could not open workspace file", error))?;
        #[cfg(not(unix))]
        let file = File::open(self.checked_path(&components)?)
            .map_err(|error| format!("could not open workspace file: {error}"))?;

        if !file
            .metadata()
            .map_err(|error| format!("could not inspect opened file: {error}"))?
            .is_file()
        {
            return Err("path is not a regular file".into());
        }
        Ok(file)
    }

    #[cfg(unix)]
    fn open_directory_components(&self, components: &[OsString]) -> io::Result<File> {
        let mut directory = self.directory.try_clone()?;
        for component in components {
            directory = open_at(
                &directory,
                component,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )?;
        }
        Ok(directory)
    }

    #[cfg(unix)]
    fn open_file_components(&self, components: &[OsString]) -> io::Result<File> {
        let parent = self.open_directory_components(&components[..components.len() - 1])?;
        open_at(
            &parent,
            components.last().expect("non-empty path checked"),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    }

    #[cfg(not(unix))]
    fn checked_path(&self, components: &[OsString]) -> Result<PathBuf, String> {
        let mut candidate = self.canonical_path.clone();
        for (index, component) in components.iter().enumerate() {
            candidate.push(component);
            let metadata = fs::symlink_metadata(&candidate)
                .map_err(|error| format!("could not inspect workspace path: {error}"))?;
            if metadata.file_type().is_symlink() {
                return Err("symlinks are not followed".into());
            }
            if index + 1 < components.len() && !metadata.is_dir() {
                return Err("a path component is not a directory".into());
            }
        }
        let canonical = candidate
            .canonicalize()
            .map_err(|error| format!("could not resolve workspace path: {error}"))?;
        if !canonical.starts_with(&self.canonical_path) {
            return Err("path resolves outside the workspace".into());
        }
        Ok(canonical)
    }
}

fn relative_components(relative: &str) -> Result<Vec<OsString>, String> {
    let requested = Path::new(relative);
    if requested.is_absolute() {
        return Err("absolute paths are not allowed".into());
    }
    let mut components = Vec::new();
    for component in requested.components() {
        match component {
            Component::Normal(name) => components.push(name.to_os_string()),
            Component::CurDir => {}
            _ => return Err("path traversal is not allowed".into()),
        }
    }
    Ok(components)
}

#[cfg(unix)]
fn open_absolute_directory(path: &Path) -> io::Result<File> {
    let mut directory = File::open("/")?;
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => {
                directory = open_at(
                    &directory,
                    name,
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )?;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "workspace root must be an absolute normalized path",
                ));
            }
        }
    }
    Ok(directory)
}

#[cfg(unix)]
fn describe_open_error(operation: &str, error: io::Error) -> String {
    match error.raw_os_error() {
        Some(libc::ELOOP) | Some(libc::ENOTDIR) => {
            format!("{operation}: symlinks or non-directory path components are rejected")
        }
        _ => format!("{operation}: {error}"),
    }
}

#[cfg(unix)]
fn open_at(parent: &File, component: &std::ffi::OsStr, flags: libc::c_int) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let component = CString::new(component.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            component.as_ptr(),
            flags,
            0 as libc::mode_t,
        )
    };
    if descriptor < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }
}

#[cfg(unix)]
fn directory_handle_path(directory: &File) -> PathBuf {
    use std::os::fd::AsRawFd;

    let descriptor = directory.as_raw_fd();
    let proc_path = PathBuf::from(format!("/proc/self/fd/{descriptor}"));
    if proc_path.exists() {
        proc_path
    } else {
        PathBuf::from(format!("/dev/fd/{descriptor}"))
    }
}
