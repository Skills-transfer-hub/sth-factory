//! Process supervision and Windows path handling shared with the desktop Git client.
use anyhow::Result;
#[cfg(windows)]
use anyhow::ensure;
use process_wrap::std::ChildWrapper;
use std::path::Path;
#[cfg(windows)]
use std::{
    thread,
    time::{Duration, Instant},
};

pub fn stop_child(child: &mut dyn ChildWrapper) {
    let _ = child.start_kill();
    #[cfg(not(windows))]
    let _ = child.wait();
    #[cfg(windows)]
    {
        // process-wrap 10.0.1 can consume the job-empty notification in
        // try_wait(); waiting on the job again can then block forever.
        // Terminate the whole job above, but only poll its leader here.
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(1)
            && matches!(child.inner_mut().try_wait(), Ok(None))
        {
            thread::sleep(Duration::from_millis(10));
        }
    }
}
#[cfg(windows)]
fn ensure_git_win32_path(path: &str) -> Result<()> {
    for component in path.trim_matches('\\').split('\\') {
        if component.is_empty() {
            continue;
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let dos_device = matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
            || ["COM", "LPT"].into_iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            });
        ensure!(
            !dos_device
                && !component.ends_with(['.', ' '])
                && !component.contains(['/', ':', '<', '>', '"', '|', '?', '*'])
                && !component.chars().any(|c| c < ' '),
            "Git cannot safely normalize this Windows path"
        );
    }
    Ok(())
}

pub fn path_arg(path: &Path) -> Result<String> {
    let arg = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Chemin Git illisible."))?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};

        // std::fs::canonicalize emits verbatim Windows paths. Git for Windows
        // rewrites the separators and rejects //?/ when creating worktrees.
        if let Some(Component::Prefix(prefix)) = path.components().next() {
            match prefix.kind() {
                Prefix::VerbatimDisk(_) => {
                    if let Some(disk) = arg.strip_prefix(r"\\?\") {
                        ensure_git_win32_path(&disk[2..])?;
                        return Ok(disk.to_owned());
                    }
                }
                Prefix::VerbatimUNC(..) => {
                    if let Some(unc) = arg.strip_prefix(r"\\?\UNC\") {
                        ensure_git_win32_path(unc)?;
                        return Ok(format!(r"\\{unc}"));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(arg.to_owned())
}
