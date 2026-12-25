use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

use crate::wayland::strings::{LONGEST_NAME, MOST_MIME_TYPES};
use crate::xwayland::wm::Wm;

const UTF8_TEXT: &str = "text/plain;charset=utf-8";
const TEXT: &str = "text/plain";

impl Wm {
    pub(super) fn mime_types_of(&self, targets: &[u32]) -> Vec<(String, u32)> {
        let mut offered = Vec::new();
        for &target in targets.iter().take(MOST_MIME_TYPES) {
            if target == self.atoms.UTF8_STRING {
                offered.push((UTF8_TEXT.to_owned(), target));
            } else if target == u32::from(AtomEnum::STRING) || target == self.atoms.TEXT {
                if !offered.iter().any(|(mime, _)| mime == TEXT) {
                    offered.push((TEXT.to_owned(), target));
                }
            } else if let Some(name) = self
                .connection
                .get_atom_name(target)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                .filter(|name| {
                    name.contains('/') && !name.contains('\0') && name.len() <= LONGEST_NAME
                })
            {
                offered.push((name, target));
            }
        }
        offered
    }

    pub(super) fn target_of(&self, mime_type: &str) -> Option<u32> {
        match mime_type {
            UTF8_TEXT => Some(self.atoms.UTF8_STRING),
            TEXT => Some(AtomEnum::STRING.into()),
            _ => Some(
                self.connection
                    .intern_atom(false, mime_type.as_bytes())
                    .ok()?
                    .reply()
                    .ok()?
                    .atom,
            ),
        }
    }

    pub(super) fn mime_type_for(&self, target: u32, mime_types: &[String]) -> Option<String> {
        let wanted: Vec<String> = if target == self.atoms.UTF8_STRING
            || target == self.atoms.TEXT
            || target == u32::from(AtomEnum::STRING)
        {
            [UTF8_TEXT, TEXT].map(str::to_owned).to_vec()
        } else {
            let name = self.connection.get_atom_name(target).ok()?.reply().ok()?;
            vec![String::from_utf8_lossy(&name.name).into_owned()]
        };
        wanted
            .into_iter()
            .find(|mime_type| mime_types.contains(mime_type))
    }
}
