use x11rb::cursor::Handle;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt};
use x11rb::resource_manager::Database;

use crate::xwayland::wm::Wm;

const ROOT_CURSOR: &str = "left_ptr";

pub(super) fn follow_root_cursor(wm: &mut Wm, theme: &str, size: i32, resources: &str) {
    let wanted = (theme.to_owned(), size);
    if wm.root_cursor.as_ref() == Some(&wanted) {
        return;
    }
    let database = Database::new_from_data(resources.as_bytes());
    let Some(cursor) = Handle::new(&wm.connection, 0, &database)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|handle| handle.load_cursor(&wm.connection, ROOT_CURSOR).ok())
    else {
        return;
    };
    let _ = wm
        .connection
        .change_window_attributes(wm.root, &ChangeWindowAttributesAux::new().cursor(cursor));
    let _ = wm.connection.free_cursor(cursor);
    wm.root_cursor = Some(wanted);
}
