//! Le démarrage de Node (`start` et `seedDemo` de `packages/core/src`) : une fois l'endpoint OPA
//! à l'écoute — Trino l'interroge avant chaque requête, celles du service comprises —, les
//! catalogues Trino recréés, puis, avec `DEMO=1` sur une instance vide, l'instance de
//! démonstration : ses comptes, ses deux espaces et leurs sources, et le job `demo_content`.

use eodia_base::actor::{Actor, Via};
use eodia_base::jobs::{enqueue, Enqueue};
use eodia_base::users::{create_user, NewUser};
use eodia_base::workspaces::{add_member, default_workspace};
use eodia_base::{db, trino, AppError, Shared};
use eodia_sources::{catalogs, datasources};
use serde_json::{json, Value};
use std::time::Duration;

use crate::account::{needs_setup, DEMO_ADMIN_EMAIL, DEMO_ADMIN_PASSWORD, DEMO_ANALYST_EMAIL};

/// L'auteur du contenu de la démo : sans mot de passe, personne ne se connecte sous son nom.
pub const DEMO_AUTHOR_EMAIL: &str = "equipe-data@eodia.local";

/// `start(core, { worker })` sans le worker, que l'appelant lance ensuite : `log` préfixe comme
/// Node (`[eodia]` pour l'API, `[eodia-worker]` pour le worker seul).
pub async fn start(st: &Shared, runs_worker: bool, log: &(dyn Fn(&str) + Sync)) {
    // La démo est créée par le processus qui fait tourner les jobs (son contenu en est un), une
    // fois que Trino accepte les requêtes.
    let seeding = st.cfg.demo && runs_worker && needs_setup(st).await.unwrap_or(false);
    let (up, version) = if seeding { trino_ready(st, log).await } else { trino::info(st).await };
    if up {
        match datasources::ensure_catalogs(st).await {
            Ok(ensured) => {
                if !ensured.created.is_empty() {
                    log(&format!("Trino {} : catalogues recréés ({})", version.as_deref().unwrap_or("undefined"), ensured.created.join(", ")));
                }
                for (catalog, error) in &ensured.failed {
                    log(&format!("catalogue {catalog} non recréé : {error}"));
                }
            }
            Err(e) => log(&format!("Trino répond mais refuse les requêtes : {}", e.message)),
        }
    } else {
        log(&format!("Trino injoignable ({}) : les requêtes échoueront jusqu'à son démarrage.", st.cfg.trino_url));
    }
    if seeding && up {
        match seed_demo(st).await {
            Ok(true) => log("instance de démonstration créée (admin@eodia.local / eodia-insights)"),
            Ok(false) => {}
            Err(e) => log(&format!("démo non créée : {}", e.message)),
        }
    }
}

/// `trinoReady` : Trino debout et qui accepte les requêtes (l'OPA répond), attendu trois minutes au plus.
async fn trino_ready(st: &Shared, log: &(dyn Fn(&str) + Sync)) -> (bool, Option<String>) {
    for i in 0..90 {
        let info = trino::info(st).await;
        if info.0 && catalogs::catalogs(st).await.is_ok() {
            return info;
        }
        if i == 0 {
            log("démo : en attente de Trino…");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    trino::info(st).await
}

fn id_of(v: &Value) -> String {
    v.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
}

/// `seedDemo` : `false` si l'instance a déjà quelqu'un.
pub async fn seed_demo(st: &Shared) -> Result<bool, AppError> {
    if !needs_setup(st).await? {
        return Ok(false);
    }
    // Deux espaces : celui de la boutique et celui de son service client, chacun sa source,
    // partagée avec l'autre.
    let c = st.db().await?;
    let arvor = default_workspace(&c).await?;
    db::exec(
        &c,
        "UPDATE workspace SET name = 'Maison Arvor', description = 'La boutique en ligne : ventes, marketing, catalogue, logistique.', color = 'green', icon = 'store'
     WHERE id = $1",
        &[db::Param::Json(arvor.clone().into())],
    )
    .await?;
    drop(c);
    let user = |email: &str, password: Option<&str>, name: &str, admin: bool| NewUser {
        email: email.into(),
        name: name.into(),
        password: password.map(String::from),
        admin,
        ..Default::default()
    };
    let admin = create_user(st, &user(DEMO_ADMIN_EMAIL, Some(DEMO_ADMIN_PASSWORD), "Marc Jamain", true)).await?;
    let analyst = create_user(
        st,
        &NewUser { attributes: vec![("region".into(), "Bretagne".into())], ..user(DEMO_ANALYST_EMAIL, Some(DEMO_ADMIN_PASSWORD), "Camille Durand", false) },
    )
    .await?;
    let author = create_user(st, &user(DEMO_AUTHOR_EMAIL, None, "Équipe data", true)).await?;
    let actor = Actor::new(author.clone(), arvor.clone(), Via::System);
    let care = id_of(&Value::Object(
        crate::spaces::create_workspace(
            st,
            &actor,
            &json!({
                "name": "Service client",
                "description": "Les tickets du support, la satisfaction et les agents.",
                "color": "violet",
                "icon": "headset",
            }),
        )
        .await?,
    ));
    add_member(&st.db().await?, &care, &admin, "admin").await?;
    st.changed();
    let care_actor = Actor::new(author.clone(), care.clone(), Via::System);
    let demo = &st.cfg.demo_sources;
    let sources = async {
        let boutique = datasources::create_datasource(
            st,
            &actor,
            &json!({
                "name": "Boutique",
                "engine": "postgresql",
                "catalog": "boutique",
                "description": "Base transactionnelle de la boutique en ligne : catalogue, clients, commandes, avis, objectifs et dépenses marketing.",
                "config": {
                    "host": demo.postgres_host,
                    "port": demo.postgres_port,
                    "database": "boutique",
                    "user": "lecteur",
                    "password": "lecteur",
                    "ssl": false,
                },
                "schedule": "daily",
            }),
        )
        .await?;
        let support = datasources::create_datasource(
            st,
            &care_actor,
            &json!({
                "name": "Support client",
                "engine": "mongodb",
                "catalog": "support",
                "description": "Tickets du service client et parcours des visiteurs du site (MongoDB).",
                "config": { "connection_url": demo.mongo_url },
                "schedule": "daily",
            }),
        )
        .await?;
        // La boutique lit les tickets et les visites ; le service client, les clients et commandes.
        datasources::share_datasource(st, &actor, &id_of(&boutique), std::slice::from_ref(&care)).await?;
        datasources::share_datasource(st, &care_actor, &id_of(&support), std::slice::from_ref(&arvor)).await?;
        Ok::<_, AppError>(())
    };
    if let Err(e) = sources.await {
        eprintln!("[demo] sources non créées : {}", e.message);
        return Ok(true);
    }
    // Le contenu a besoin de la structure synchronisée : mis en file après les deux synchros.
    enqueue(st, "demo_content", &json!({ "user": author, "admin": admin, "analyst": analyst, "arvor": arvor, "care": care }), Enqueue::default()).await?;
    Ok(true)
}
