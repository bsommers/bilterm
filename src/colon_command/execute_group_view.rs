//! Executes `:groupview ...` (milestone AV, AV0).

use crate::wm::WindowManager;
use crate::wm::group_view::op::GroupViewOp;

/// Runs one op through `WindowManager::group_view_apply`; a refusal becomes the status message.
pub(super) fn execute_group_view(wm: &mut WindowManager, op: GroupViewOp) -> bool {
    if let Err(e) = wm.group_view_apply(op) {
        wm.active_pane_mut().set_status_message(Some(e));
    }
    false
}
