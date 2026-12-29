use super::{Policy, Support};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn support() -> Result<Support, String> {
    Err("this system has no supported way to protect the computer from agents".into())
}

pub fn command<S: AsRef<OsStr>>(_: &Policy, _: &Path, _: &[S], _: &[PathBuf], _: Option<&Path>) -> io::Result<Command> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn run_helper_if_requested() {}
