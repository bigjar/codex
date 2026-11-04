//! Read-only project boundary around the official loader's filesystem API.
use codex_exec_server::{
    CopyOptions, CreateDirectoryOptions, ExecutorFileSystem, ExecutorFileSystemFuture,
    FileMetadata, FileSystemReadStream, FileSystemSandboxContext, GetMetadataOptions, LOCAL_FS,
    ReadDirectoryEntry, ReadFileOptions, RemoveOptions, WalkOptions, WalkOutcome, WriteFileOptions,
};
use codex_utils_path_uri::PathUri;
use std::{io, path::PathBuf};

pub(super) struct ProjectFiles {
    root: PathBuf,
}

impl ProjectFiles {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn checked(&self, path: &PathUri) -> io::Result<PathUri> {
        let path = path.to_abs_path()?;
        let resolved = path.as_path().canonicalize()?;
        // NotFound also terminates official ancestor-manifest probes at the
        // project boundary, without reading the user's home or other projects.
        if !resolved.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "技能路径超出当前项目",
            ));
        }
        Ok(PathUri::from_abs_path(
            &codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(resolved)?,
        ))
    }
}

fn read_only<'a, T: Send + 'a>() -> ExecutorFileSystemFuture<'a, T> {
    Box::pin(async {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "技能加载仅允许读取",
        ))
    })
}

impl ExecutorFileSystem for ProjectFiles {
    fn canonicalize<'a>(
        &'a self,
        path: &'a PathUri,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, PathUri> {
        Box::pin(async move { self.checked(path) })
    }

    fn read_file<'a>(
        &'a self,
        path: &'a PathUri,
        options: ReadFileOptions,
        sandbox: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, Vec<u8>> {
        Box::pin(async move {
            let path = self.checked(path)?;
            let metadata = LOCAL_FS
                .get_metadata(&path, GetMetadataOptions::default(), sandbox)
                .await?;
            if !metadata.is_file || metadata.size > super::MAX_CONTENT_BYTES as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "技能文件不是普通文件或超过240000字节",
                ));
            }
            let bytes = LOCAL_FS.read_file(&path, options, sandbox).await?;
            if bytes.len() > super::MAX_CONTENT_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "技能文件超过240000字节",
                ));
            }
            Ok(bytes)
        })
    }

    fn read_file_stream<'a>(
        &'a self,
        _: &'a PathUri,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, FileSystemReadStream> {
        // The loader uses bounded read_file_text, not arbitrary streaming reads.
        read_only()
    }

    fn get_metadata<'a>(
        &'a self,
        path: &'a PathUri,
        options: GetMetadataOptions,
        sandbox: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, FileMetadata> {
        Box::pin(async move {
            LOCAL_FS
                .get_metadata(&self.checked(path)?, options, sandbox)
                .await
        })
    }

    fn read_directory<'a>(
        &'a self,
        path: &'a PathUri,
        sandbox: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, Vec<ReadDirectoryEntry>> {
        Box::pin(async move { LOCAL_FS.read_directory(&self.checked(path)?, sandbox).await })
    }

    fn walk<'a>(
        &'a self,
        path: &'a PathUri,
        options: WalkOptions,
        sandbox: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, WalkOutcome> {
        Box::pin(async move {
            let mut outcome = LOCAL_FS
                .walk(&self.checked(path)?, options, sandbox)
                .await?;
            // Official discovery owns traversal/depth/cycle handling. Restrict
            // candidates before its metadata and SKILL.md reads follow links.
            outcome
                .entries
                .retain(|entry| self.checked(&entry.path).is_ok());
            Ok(outcome)
        })
    }

    fn write_file<'a>(
        &'a self,
        _: &'a PathUri,
        _: Vec<u8>,
        _: WriteFileOptions,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, ()> {
        read_only()
    }
    fn create_directory<'a>(
        &'a self,
        _: &'a PathUri,
        _: CreateDirectoryOptions,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, ()> {
        read_only()
    }
    fn remove<'a>(
        &'a self,
        _: &'a PathUri,
        _: RemoveOptions,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, ()> {
        read_only()
    }
    fn copy<'a>(
        &'a self,
        _: &'a PathUri,
        _: &'a PathUri,
        _: CopyOptions,
        _: Option<&'a FileSystemSandboxContext>,
    ) -> ExecutorFileSystemFuture<'a, ()> {
        read_only()
    }
}
