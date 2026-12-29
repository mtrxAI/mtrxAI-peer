//! The helper process on its own, for the tests of this crate. The peer and the desktop app are
//! their own helpers.

fn main() {
    agent_sandbox::run_helper_if_requested();
}
