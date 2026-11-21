//! PostgreSQL, comme `pg` : `statement_timeout` de 60 s, `ssl` sans vérifier le certificat.

use super::{b, io_message, n, s, NativeColumn, NativeForeignKey, NativeIntrospection, NativeTable, TIMEOUT_MS};
use crate::catalogs::Settings;
use futures_util::future::BoxFuture;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect, TlsStream};
use tokio_postgres::{Client, NoTls};

/// The text of a failure, as node-pg's `err.message`.
fn message(err: &tokio_postgres::Error, host: &str, port: u16) -> String {
    if let Some(db) = err.as_db_error() {
        return db.message().to_string();
    }
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(e) = source {
        if let Some(io) = e.downcast_ref::<io::Error>() {
            return io_message(io, host, port);
        }
        source = e.source();
    }
    err.to_string()
}

async fn client(st: &Settings) -> Result<Client, String> {
    let (host, port) = (s(st, "host"), n(st, "port", 5432));
    let mut cfg = tokio_postgres::Config::new();
    cfg.host(&host).port(port).dbname(s(st, "database")).user(s(st, "user")).password(s(st, "password"));
    cfg.connect_timeout(Duration::from_millis(TIMEOUT_MS));
    cfg.options("-c statement_timeout=60000");
    cfg.application_name("eodia-insights");
    let ssl = b(st, "ssl");
    if ssl {
        cfg.ssl_mode(tokio_postgres::config::SslMode::Require);
    }
    // Each address of the host in turn, as node-pg: once a server answers, its word is final (a
    // wrong password is not hidden behind a later address that refuses the connection).
    let addrs: Vec<std::net::IpAddr> = match host.parse::<std::net::IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) if host.starts_with('/') => vec![],
        Err(_) => tokio::net::lookup_host((host.as_str(), port)).await.map(|it| it.map(|a| a.ip()).collect()).unwrap_or_default(),
    };
    let mut last = None;
    for ip in &addrs {
        let mut one = cfg.clone();
        one.hostaddr(*ip);
        match open(&one, ssl).await {
            Ok(c) => return Ok(c),
            Err(e) if e.as_db_error().is_some() => return Err(message(&e, &host, port)),
            Err(e) => last = Some(e),
        }
    }
    match last {
        Some(e) => Err(message(&e, &host, port)),
        None => open(&cfg, ssl).await.map_err(|e| message(&e, &host, port)),
    }
}

async fn open(cfg: &tokio_postgres::Config, ssl: bool) -> Result<Client, tokio_postgres::Error> {
    if ssl {
        let (client, conn) = cfg.connect(UnverifiedTls::new()).await?;
        tokio::spawn(conn);
        Ok(client)
    } else {
        let (client, conn) = cfg.connect(NoTls).await?;
        tokio::spawn(conn);
        Ok(client)
    }
}

pub(super) async fn version(st: &Settings) -> Result<Option<String>, String> {
    let c = client(st).await?;
    let row = c.query_one("SELECT version() AS v", &[]).await.map_err(|e| message(&e, "", 0))?;
    let v: Option<String> = row.get(0);
    Ok(Some(v.unwrap_or_default().split(" on ").next().unwrap_or_default().to_string()))
}

pub(super) async fn introspect(st: &Settings) -> Result<NativeIntrospection, String> {
    let c = client(st).await?;
    let err = |e: tokio_postgres::Error| message(&e, "", 0);
    let tables = c
        .query(
            "
      SELECT n.nspname AS schema, c.relname AS name, obj_description(c.oid, 'pg_class') AS comment,
             CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END AS rows
      FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
      WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
        AND n.nspname NOT LIKE 'pg_toast%' AND n.nspname NOT LIKE 'pg_temp%'",
            &[],
        )
        .await
        .map_err(err)?;
    let columns = c
        .query(
            "
      SELECT n.nspname AS schema, c.relname AS table, a.attname AS name,
             col_description(c.oid, a.attnum) AS comment, format_type(a.atttypid, a.atttypmod) AS type,
             NOT a.attnotnull AS nullable,
             EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY(i.indkey)) AS pk
      FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace
      WHERE a.attnum > 0 AND NOT a.attisdropped AND c.relkind IN ('r', 'p', 'v', 'm', 'f')
        AND n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg_toast%'",
            &[],
        )
        .await
        .map_err(err)?;
    let fks = c
        .query(
            "
      SELECT ns.nspname AS schema, cl.relname AS table, att.attname AS column,
             nr.nspname AS ref_schema, clr.relname AS ref_table, attr.attname AS ref_column
      FROM pg_constraint con
      JOIN pg_class cl ON cl.oid = con.conrelid JOIN pg_namespace ns ON ns.oid = cl.relnamespace
      JOIN pg_class clr ON clr.oid = con.confrelid JOIN pg_namespace nr ON nr.oid = clr.relnamespace
      JOIN LATERAL unnest(con.conkey, con.confkey) AS k(col, refcol) ON true
      JOIN pg_attribute att ON att.attrelid = con.conrelid AND att.attnum = k.col
      JOIN pg_attribute attr ON attr.attrelid = con.confrelid AND attr.attnum = k.refcol
      WHERE con.contype = 'f' AND array_length(con.conkey, 1) = 1",
            &[],
        )
        .await
        .map_err(err)?;
    Ok(NativeIntrospection {
        tables: tables
            .iter()
            .map(|r| NativeTable { schema: r.get(0), name: r.get(1), comment: r.get(2), row_estimate: r.get::<_, Option<i64>>(3).map(|v| v as f64) })
            .collect(),
        columns: columns
            .iter()
            .map(|r| NativeColumn {
                schema: r.get(0),
                table: r.get(1),
                name: r.get(2),
                comment: r.get(3),
                native_type: r.get(4),
                pk: r.get(6),
                nullable: r.get(5),
            })
            .collect(),
        foreign_keys: fks
            .iter()
            .map(|r| NativeForeignKey { schema: r.get(0), table: r.get(1), column: r.get(2), ref_schema: r.get(3), ref_table: r.get(4), ref_column: r.get(5) })
            .collect(),
        missing: None,
    })
}

// ── TLS sans vérification du certificat (`ssl: { rejectUnauthorized: false }`) ──

#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[derive(Clone)]
struct UnverifiedTls(Arc<rustls::ClientConfig>);

impl UnverifiedTls {
    fn new() -> Self {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("versions TLS")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerify(provider)))
            .with_no_client_auth();
        Self(Arc::new(cfg))
    }
}

struct Connect {
    cfg: Arc<rustls::ClientConfig>,
    name: rustls::pki_types::ServerName<'static>,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> MakeTlsConnect<S> for UnverifiedTls {
    type Stream = Stream<S>;
    type TlsConnect = Connect;
    type Error = io::Error;
    fn make_tls_connect(&mut self, domain: &str) -> Result<Connect, io::Error> {
        let name = rustls::pki_types::ServerName::try_from(domain.to_string()).map_err(io::Error::other)?;
        Ok(Connect { cfg: self.0.clone(), name })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> TlsConnect<S> for Connect {
    type Stream = Stream<S>;
    type Error = io::Error;
    type Future = BoxFuture<'static, io::Result<Stream<S>>>;
    fn connect(self, stream: S) -> Self::Future {
        Box::pin(async move { Ok(Stream(tokio_rustls::TlsConnector::from(self.cfg).connect(self.name, stream).await?)) })
    }
}

pub(super) struct Stream<S>(tokio_rustls::client::TlsStream<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for Stream<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Stream<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> TlsStream for Stream<S> {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}
