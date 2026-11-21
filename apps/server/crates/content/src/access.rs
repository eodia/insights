//! Droits sur le contenu (`content/access.ts`), deux mécanismes qui se cumulent :
//! - droits de dossier par groupe (`none`, `view`, `edit`, `manage`), hérités par les
//!   sous-dossiers sauf surcharge ;
//! - partage d'un élément (ou d'un dossier) à une personne ou un groupe, `view` ou `edit`.
//!
//! L'accès effectif est l'union : dossier parent, partages directs, propriété. Un dossier
//! personnel appartient à son propriétaire ; les administrateurs les voient tous.

use crate::common::{many, text};
use eodia_base::db::Row;
use eodia_base::decide::{is_admin, principal, user_of};
use eodia_base::params;
use eodia_base::snapshot::Snapshot;
use eodia_base::{AppError, AppState};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A person's access to an element, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    None,
    View,
    Edit,
    Manage,
}

impl Access {
    pub fn parse(s: &str) -> Self {
        match s {
            "view" => Access::View,
            "edit" => Access::Edit,
            "manage" => Access::Manage,
            _ => Access::None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Access::None => "none",
            Access::View => "view",
            Access::Edit => "edit",
            Access::Manage => "manage",
        }
    }
    /// `atLeastAccess`.
    pub fn at_least(self, min: Access) -> bool {
        self >= min
    }
}

#[derive(Debug, Clone)]
pub struct FolderNode {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub personal: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Clone)]
struct Share {
    principal_kind: String,
    principal_id: String,
    access: Access,
}

/// The content of a space as a person may reach it (`ContentIndex`).
pub struct ContentIndex {
    pub snap: Arc<Snapshot>,
    pub user_id: String,
    /// Their identity in the space (`userOf`).
    pub who: String,
    pub workspace: String,
    pub folders: HashMap<String, FolderNode>,
    perms: HashMap<String, HashMap<String, Access>>,
    shares: HashMap<String, Vec<Share>>,
    memo: Mutex<HashMap<String, Access>>,
    groups: Vec<String>,
    /// Administers the space (or the instance).
    pub admin: bool,
    /// May enter the space at all.
    pub member: bool,
}

fn s(r: &Row, k: &str) -> String {
    text(r, k).unwrap_or_default().to_string()
}

impl ContentIndex {
    pub fn new(snap: Arc<Snapshot>, user_id: &str, workspace_id: &str, folders: &[Row], perms: &[Row], shares: &[Row]) -> Self {
        let who = principal(user_id, workspace_id);
        let me = user_of(&snap, &who);
        let admin = is_admin(&snap, &who);
        let mut p: HashMap<String, HashMap<String, Access>> = HashMap::new();
        for r in perms {
            p.entry(s(r, "folder_id")).or_default().insert(s(r, "group_id"), Access::parse(text(r, "access").unwrap_or("")));
        }
        let mut sh: HashMap<String, Vec<Share>> = HashMap::new();
        for r in shares {
            sh.entry(format!("{}:{}", s(r, "item_kind"), s(r, "item_id"))).or_default().push(Share {
                principal_kind: s(r, "principal_kind"),
                principal_id: s(r, "principal_id"),
                access: Access::parse(text(r, "access").unwrap_or("")),
            });
        }
        let folders = folders
            .iter()
            .map(|r| {
                let f = FolderNode {
                    id: s(r, "id"),
                    parent: text(r, "parent").map(String::from),
                    name: s(r, "name"),
                    personal: text(r, "personal").map(String::from),
                    archived: r.get("archived").and_then(|v| v.as_bool()).unwrap_or(false),
                };
                (f.id.clone(), f)
            })
            .collect();
        Self {
            user_id: user_id.to_string(),
            workspace: workspace_id.to_string(),
            who,
            folders,
            perms: p,
            shares: sh,
            memo: Mutex::new(HashMap::new()),
            groups: me.as_ref().map(|u| u.groups.iter().cloned().collect()).unwrap_or_default(),
            member: me.is_some(),
            admin,
            snap,
        }
    }

    /// What the shares of an element give the person.
    pub fn shared_access(&self, kind: &str, id: &str) -> Access {
        let mut out = Access::None;
        for s in self.shares.get(&format!("{kind}:{id}")).map(Vec::as_slice).unwrap_or(&[]) {
            if (s.principal_kind == "user" && s.principal_id == self.user_id) || (s.principal_kind == "group" && self.groups.contains(&s.principal_id)) {
                out = out.max(s.access);
            }
        }
        out
    }

    fn parent_of(&self, id: &str) -> Option<&str> {
        self.folders.get(id).and_then(|f| f.parent.as_deref())
    }

    /// The person's access to a folder: nearest explicit right per group, personal ownership, shares.
    pub fn folder(&self, id: Option<&str>) -> Access {
        if !self.member {
            return Access::None;
        }
        let Some(id) = id else {
            return if self.admin { Access::Manage } else { Access::View };
        };
        if let Some(a) = self.memo.lock().unwrap().get(id) {
            return *a;
        }
        let mut out = Access::None;
        if self.folders.contains_key(id) {
            if let Some(root) = self.personal_root(id) {
                out = if root == self.user_id || self.admin { Access::Manage } else { Access::None };
            } else if self.admin {
                out = Access::Manage;
            } else {
                for g in &self.groups {
                    // The nearest folder, this one or an ancestor, with a right for this group.
                    let mut cursor = Some(id);
                    while let Some(c) = cursor {
                        if let Some(right) = self.perms.get(c).and_then(|m| m.get(g)) {
                            out = out.max(*right);
                            break;
                        }
                        cursor = self.parent_of(c);
                    }
                }
            }
            // A folder shared — or one of its ancestors — opens its content.
            let mut cursor = Some(id);
            while let Some(c) = cursor {
                out = out.max(self.shared_access("folder", c));
                cursor = self.parent_of(c);
            }
        }
        self.memo.lock().unwrap().insert(id.to_string(), out);
        out
    }

    pub fn personal_root(&self, id: &str) -> Option<String> {
        let mut cursor = Some(id);
        let mut guard = 0;
        while let Some(c) = cursor {
            if guard >= 64 {
                break;
            }
            guard += 1;
            let f = self.folders.get(c)?;
            if let Some(p) = &f.personal {
                return Some(p.clone());
            }
            cursor = f.parent.as_deref();
        }
        None
    }

    /// An item's access: its folder's, its shares', and `edit` for its author.
    pub fn item(&self, kind: &str, id: &str, folder: Option<&str>, created_by: Option<&str>) -> Access {
        // Every element lives in a folder (a dashboard's own questions, through their dashboard):
        // one outside the space's folders is outside the space.
        let Some(folder) = folder.filter(|f| self.folders.contains_key(*f)) else { return Access::None };
        let mut out = self.folder(Some(folder)).max(self.shared_access(kind, id));
        let mine = created_by == Some(self.user_id.as_str());
        if mine && out == Access::View {
            out = Access::Edit;
        }
        if mine && out == Access::None && self.personal_root(folder).as_deref() == Some(self.user_id.as_str()) {
            out = Access::Manage;
        }
        out
    }

    /// The folders from the root down to `id`: `[{id, name}]`.
    pub fn path(&self, id: Option<&str>) -> Vec<serde_json::Value> {
        let mut out = vec![];
        let mut cursor = id;
        let mut guard = 0;
        while let Some(c) = cursor {
            if guard >= 64 {
                break;
            }
            guard += 1;
            let Some(f) = self.folders.get(c) else { break };
            out.insert(0, serde_json::json!({ "id": f.id, "name": f.name }));
            cursor = f.parent.as_deref();
        }
        out
    }
}

/// The content of the person's space as they may reach it (`contentIndex`).
pub async fn content_index(st: &AppState, user_id: &str, workspace_id: &str) -> Result<ContentIndex, AppError> {
    let snap = st.snapshot().await?;
    let ws = params![workspace_id];
    let (folders, perms, shares) = tokio::try_join!(
        many(
            st,
            "SELECT id, parent_id AS parent, name, personal_owner_id AS personal, archived FROM folder WHERE workspace_id = $1",
            &ws
        ),
        many(
            st,
            "SELECT p.folder_id, p.group_id, p.access FROM folder_permission p JOIN folder f ON f.id = p.folder_id WHERE f.workspace_id = $1",
            &ws
        ),
        many(st, "SELECT item_kind, item_id, principal_kind, principal_id, access FROM item_share", &params![]),
    )?;
    Ok(ContentIndex::new(snap, user_id, workspace_id, &folders, &perms, &shares))
}

/// A question with what its access depends on: its folder, or the dashboard it belongs to.
pub const QUESTION_ROWS: &str = "SELECT q.*, d.name AS dashboard_name, d.folder_id AS dashboard_folder, d.created_by AS dashboard_owner, d.theme_id AS dashboard_theme
  FROM question q LEFT JOIN dashboard d ON d.id = q.dashboard_id";

/// A question's access (`questionAccess`): a dashboard's own question takes its dashboard's,
/// plus its own shares. `r` is a row of [`QUESTION_ROWS`].
pub fn question_access(idx: &ContentIndex, r: &Row) -> Access {
    let id = text(r, "id").unwrap_or_default();
    let kind = text(r, "type").unwrap_or("question");
    let Some(dashboard) = text(r, "dashboard_id") else {
        return idx.item(kind, id, text(r, "folder_id"), text(r, "created_by"));
    };
    // Its dashboard says whether it is in the space at all; its own shares may then open it more.
    let via = idx.item("dashboard", dashboard, text(r, "dashboard_folder"), text(r, "dashboard_owner"));
    if via == Access::None {
        Access::None
    } else {
        via.max(idx.shared_access(kind, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn row(v: Value) -> Row {
        v.as_object().unwrap().clone()
    }

    fn index(folders: Vec<Value>, perms: Vec<Value>, shares: Vec<Value>, admin: bool) -> ContentIndex {
        let mut snap = Snapshot { admin_group: "admins".into(), ..Default::default() };
        let mut user = eodia_base::snapshot::SnapUser { id: "u1".into(), email: "u@x".into(), name: "U".into(), active: true, ..Default::default() };
        user.groups.insert("g1".into());
        if admin {
            user.groups.insert("admins".into());
        }
        snap.users.insert("u1".into(), user);
        snap.workspaces.insert("w".into(), eodia_base::snapshot::SnapWorkspace { id: "w".into(), all_group: "all".into(), archived: false });
        snap.members.entry("u1".into()).or_default().insert("w".into(), "member".into());
        snap.group_workspace.insert("g1".into(), Some("w".into()));
        let f: Vec<Row> = folders.into_iter().map(row).collect();
        let p: Vec<Row> = perms.into_iter().map(row).collect();
        let s: Vec<Row> = shares.into_iter().map(row).collect();
        ContentIndex::new(Arc::new(snap), "u1", "w", &f, &p, &s)
    }

    #[test]
    fn nearest_right_wins_and_shares_add() {
        let idx = index(
            vec![
                json!({"id": "a", "parent": null, "name": "A", "personal": null, "archived": false}),
                json!({"id": "b", "parent": "a", "name": "B", "personal": null, "archived": false}),
                json!({"id": "c", "parent": "b", "name": "C", "personal": null, "archived": false}),
                json!({"id": "p", "parent": null, "name": "Perso", "personal": "u2", "archived": false}),
                json!({"id": "mine", "parent": null, "name": "Moi", "personal": "u1", "archived": false}),
            ],
            vec![
                json!({"folder_id": "a", "group_id": "g1", "access": "edit"}),
                json!({"folder_id": "b", "group_id": "g1", "access": "none"}),
                json!({"folder_id": "a", "group_id": "all", "access": "view"}),
            ],
            vec![json!({"item_kind": "folder", "item_id": "b", "item": "", "principal_kind": "user", "principal_id": "u1", "access": "view"})],
            false,
        );
        assert_eq!(idx.folder(Some("a")), Access::Edit);
        // g1 says none on b, « all » inherits view from a; b is shared: view.
        assert_eq!(idx.folder(Some("b")), Access::View);
        assert_eq!(idx.folder(Some("c")), Access::View);
        assert_eq!(idx.folder(Some("p")), Access::None);
        assert_eq!(idx.folder(Some("mine")), Access::Manage);
        assert_eq!(idx.folder(None), Access::View);
        assert_eq!(idx.folder(Some("zz")), Access::None);
        assert_eq!(idx.item("question", "q", Some("c"), Some("u1")), Access::Edit);
        assert_eq!(idx.item("question", "q", None, Some("u1")), Access::None);
        assert_eq!(idx.item("question", "q", Some("p"), Some("u2")), Access::None);
        let path: Vec<String> = idx.path(Some("c")).iter().map(|v| v["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(path, ["A", "B", "C"]);
    }

    #[test]
    fn administrators_manage_and_dashboard_questions_follow() {
        let idx = index(vec![json!({"id": "a", "parent": null, "name": "A", "personal": "u2", "archived": false})], vec![], vec![], true);
        assert_eq!(idx.folder(None), Access::Manage);
        assert_eq!(idx.folder(Some("a")), Access::Manage);
        let q = row(json!({"id": "q", "type": "question", "folder_id": null, "created_by": "u2", "dashboard_id": "d", "dashboard_folder": "a", "dashboard_owner": "u2"}));
        assert_eq!(question_access(&idx, &q), Access::Manage);
        let lost = row(json!({"id": "q", "type": "question", "folder_id": null, "created_by": "u2", "dashboard_id": "d", "dashboard_folder": "x", "dashboard_owner": "u2"}));
        assert_eq!(question_access(&idx, &lost), Access::None);
    }
}
