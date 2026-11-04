//! Host path/byte policy around the official in-process filesystem executor.
use crate::{runtime::RunContext, types::Permission};
use anyhow::{Result, ensure};
use codex_exec_server::{CreateDirectoryOptions, GetMetadataOptions, LOCAL_FS, RemoveOptions};
use codex_utils_absolute_path::AbsolutePathBuf;
use codex_utils_path_uri::PathUri;
use futures::StreamExt;
use std::{
    io,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 240_000;

pub(crate) struct Files<'a>(&'a RunContext);

impl<'a> Files<'a> {
    pub fn new(ctx: &'a RunContext) -> Self {
        Self(ctx)
    }

    fn checked(&self, path: &Path, write: bool) -> Result<PathBuf> {
        ensure!(
            !write || self.0.request.permission_mode != Permission::ReadOnly,
            "只读模式禁止修改"
        );
        crate::workspace::project_roots::tool_path_for(
            self.0,
            path.to_str()
                .ok_or_else(|| anyhow::anyhow!("路径不是 UTF-8"))?,
            write,
        )
    }

    fn uri(&self, path: &Path, write: bool) -> Result<PathUri> {
        Ok(PathUri::from_abs_path(
            &AbsolutePathBuf::from_absolute_path(self.checked(path, write)?)?,
        ))
    }

    pub async fn read(&self, path: &Path) -> Result<Vec<u8>> {
        self.read_limit(path, MAX_BYTES).await
    }

    pub async fn read_artifact(&self, path: &Path) -> Result<Vec<u8>> {
        self.read_limit(path, crate::artifacts::FILE_LIMIT).await
    }

    async fn read_limit(&self, path: &Path, limit: usize) -> Result<Vec<u8>> {
        let path = self.uri(path, false)?;
        let metadata = LOCAL_FS
            .get_metadata(
                &path,
                GetMetadataOptions {
                    follow_symlinks: false,
                },
                None,
            )
            .await?;
        ensure!(
            metadata.is_file && metadata.size <= limit as u64,
            "不是普通文件或文件超过{limit}字节"
        );
        // LOCAL_FS is deliberately used without a command sandbox: native file
        // tools retain safe_path policy. Official regular-file opening rejects
        // devices/FIFOs; host streaming enforces our smaller actual-byte bound.
        let mut stream = tokio::select! {
            biased;
            _ = self.0.cancel.cancelled() => anyhow::bail!("任务已取消"),
            stream = LOCAL_FS.read_file_stream(&path, None) => stream?,
        };
        let mut bytes = Vec::new();
        loop {
            let chunk = tokio::select! {
                biased;
                _ = self.0.cancel.cancelled() => anyhow::bail!("任务已取消"),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk?;
            ensure!(
                bytes.len().saturating_add(chunk.len()) <= limit,
                "文件超过{limit}字节"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    pub async fn read_optional(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        match self.read(path).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub async fn read_text(&self, path: &Path) -> Result<String> {
        Ok(String::from_utf8(self.read(path).await?)?)
    }

    pub async fn remove(&self, path: &Path) -> Result<()> {
        let path = self.uri(path, true)?;
        let metadata = LOCAL_FS
            .get_metadata(
                &path,
                GetMetadataOptions {
                    follow_symlinks: false,
                },
                None,
            )
            .await?;
        ensure!(metadata.is_file, "只能删除普通文件");
        LOCAL_FS
            .remove(
                &path,
                RemoveOptions {
                    recursive: false,
                    force: false,
                    follow_symlinks: false,
                },
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn create_directory(&self, path: &Path) -> Result<()> {
        LOCAL_FS
            .create_directory(
                &self.uri(path, true)?,
                CreateDirectoryOptions {
                    recursive: true,
                    follow_symlinks: false,
                },
                None,
            )
            .await?;
        Ok(())
    }

    // ExecutorFileSystem has neither an atomic replace nor a rename operation.
    // Retain the host fsync/permissions/rename commit and recovery semantics;
    // ordinary write_file or copy+remove would weaken those contracts.
    pub fn replace(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= MAX_BYTES, "文件超过240000字节");
        crate::config::atomic_write(&self.checked(path, true)?, bytes, false)
    }

    pub fn rename(&self, source: &Path, destination: &Path) -> Result<()> {
        std::fs::rename(
            self.checked(source, true)?,
            self.checked(destination, true)?,
        )?;
        Ok(())
    }
}
