use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::sync::{Arc, RwLock};
use std::thread;

use futures_lite::StreamExt;
use luft_identity::permissions::{
    self, BACKGROUND_CLIPBOARD, FULL_ACCESS, Permission, WINDOW_CAPTURE, YES,
};
use zbus::Connection;

const PASSWORD_MANAGERS: [&str; 3] = [
    "com.onepassword.OnePassword",
    "org.keepassxc.KeePassXC",
    "com.bitwarden.desktop",
];
const FOLLOWED: [&Permission; 3] = [&FULL_ACCESS, &BACKGROUND_CLIPBOARD, &WINDOW_CAPTURE];

#[derive(Clone, Default)]
pub(crate) struct Permitted(Arc<RwLock<HashMap<&'static str, HashSet<String>>>>);

impl Permitted {
    pub(crate) fn follow() -> Self {
        let permitted = Self::default();
        let following = permitted.clone();
        thread::spawn(move || {
            if let Err(error) = zbus::block_on(following.keep_up()) {
                eprintln!("kestrel: sandboxed apps get no permissions: {error}");
            }
        });
        permitted
    }

    pub(crate) fn allows(&self, permission: &Permission, app: &str) -> bool {
        self.0
            .read()
            .expect("the permission store follower never panics while writing")
            .get(permission.table)
            .is_some_and(|apps| apps.contains(app))
    }

    async fn keep_up(&self) -> zbus::Result<()> {
        let connection = Connection::session().await?;
        let mut changes = pin!(permissions::changes(&connection).await?);
        for permission in FOLLOWED {
            self.load(&connection, permission).await?;
        }
        while let Some(table) = changes.next().await {
            if let Some(permission) = FOLLOWED
                .into_iter()
                .find(|followed| followed.table == table)
            {
                self.load(&connection, permission).await?;
            }
        }
        Ok(())
    }

    async fn load(&self, connection: &Connection, permission: &Permission) -> zbus::Result<()> {
        let apps = permissions::lookup(connection, permission.table, permission.id).await?;
        if permission.table == BACKGROUND_CLIPBOARD.table {
            for manager in PASSWORD_MANAGERS {
                if !apps.contains_key(manager) {
                    permissions::set(connection, permission.table, permission.id, manager, true)
                        .await?;
                }
            }
        }
        let allowed = apps
            .into_iter()
            .filter(|(_, answers)| answers.first().is_some_and(|answer| answer == YES))
            .map(|(app, _)| app)
            .collect();
        self.0
            .write()
            .expect("readers never panic")
            .insert(permission.table, allowed);
        Ok(())
    }
}
