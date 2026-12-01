//! Remote tmux manager window (`Modal::TmuxManager`): placeholder until the window lands.

use crate::wm::WindowManager;
use crate::wm::tmux_manage_cmd::RemoteTmuxOp;

impl WindowManager {
    /// Applies a manager-window operation (`RemoteTmuxOp::is_manager`).
    pub(crate) fn apply_tmux_manager_op(&mut self, op: &RemoteTmuxOp) {
        let _ = op;
        self.active_pane_mut().set_status_message(Some("Remote tmux manager: not available".to_string()));
    }
}
