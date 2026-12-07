use std::sync::Arc;

/// Structured progress events emitted throughout `launch_minecraft`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchProgress {
    ResolvingManifest {
        stage: String,
    },
    DownloadingRuntime {
        bytes: u64,
        total: Option<u64>,
    },
    DownloadingFiles {
        stage: String,
        completed: usize,
        total: usize,
    },
    ExtractingNatives,
    MergingOptions,
    Launching,
}

/// Thread-safe progress callback type.
pub type ProgressCallback = Arc<dyn Fn(LaunchProgress) + Send + Sync>;

pub(crate) fn emit_progress(cb: Option<&ProgressCallback>, event: LaunchProgress) {
    if let Some(f) = cb {
        f(event);
    }
}
