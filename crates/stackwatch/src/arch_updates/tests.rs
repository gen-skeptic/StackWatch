use super::*;
use flate2::{Compression, write::GzEncoder};
use sqlx::{ConnectOptions, raw_sql};

const VALID_DESC: &str = "%NAME%\nexample\n\n%VERSION%\n1:2.0-3.1\n\n%ARCH%\nany\n\n";

fn gzip_archive(path: &str, content: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut header = tar::Header::new_ustar();
    header.set_mode(0o644);
    header.set_size(content.len() as u64);
    builder
        .append_data(&mut header, path, content.as_bytes())
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

#[test]
fn packages_keep_the_full_release_for_arch_comparison() {
    for (installed, repo, expected) in [
        ("1:2.0-3.1", "1:2.0-3.2", Ordering::Less),
        ("1:2.0-3.1", "2.0-3.2", Ordering::Greater),
        ("1.0rc1-1", "1.0-1", Ordering::Less),
        ("1.0-2", "1.0-10", Ordering::Less),
        ("1.0-2", "1.0-2", Ordering::Equal),
    ] {
        assert_eq!(compare(installed, repo), Some(expected));
    }
    for invalid in [
        "1.0",
        "1.0-",
        ":1.0-1",
        "hello world",
        "1.2-rc1-1",
        "1.2-1.2.3",
    ] {
        assert_eq!(compare(invalid, "1.2-1"), None);
    }
}

#[test]
fn archive_needs_matching_package_identity_and_a_complete_trailer() {
    let data = gzip_archive("example-1:2.0-3.1/desc", VALID_DESC);
    let packages = parse_repository(&data, "core").unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages["example"].version, "1:2.0-3.1");
    assert_eq!(packages["example"].repository, "core");

    let replaced = gzip_archive("other-1:2.0-3.1/desc", VALID_DESC);
    assert!(parse_repository(&replaced, "core").is_err());
    assert!(parse_repository(&data[..data.len() - 4], "core").is_err());
    let oversized = gzip_archive(
        "example-1:2.0-3.1/desc",
        &"z".repeat(RECORD_LIMIT as usize + 1),
    );
    assert!(matches!(
        parse_repository(&oversized, "core"),
        Err(Error::Limit)
    ));
    let duplicate = format!("{VALID_DESC}%VERSION%\n9:99-1\n\n");
    assert!(parse_repository(&gzip_archive("example-1:2.0-3.1/desc", &duplicate), "core").is_err());
}

#[test]
fn mirror_age_rejects_stale_and_future_snapshots() {
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    assert_eq!(parse_sync_time(b"1800000000\n", now).unwrap(), now);
    assert!(matches!(
        parse_sync_time(b"1799900000", now),
        Err(Error::Stale)
    ));
    assert!(matches!(
        parse_sync_time(b"1800000301", now),
        Err(Error::Stale)
    ));
    assert!(matches!(
        parse_sync_time(b"<html>", now),
        Err(Error::Invalid)
    ));
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn publishes_a_complete_snapshot_and_hides_unavailable_data(
    pool: PgPool,
) -> Result<(), Error> {
    raw_sql("DO $$ BEGIN EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database()); END $$")
        .execute(&pool)
        .await?;
    let role_pass = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD")
        .expect("load the disposable PostgreSQL role fixture");
    let role = |name: &str| {
        (*pool.connect_options())
            .clone()
            .username(name)
            .password(&format!("{role_pass}-{name}"))
    };
    let migration_url = role("sw_migrator").to_url_lossy();
    crate::database::migrate(crate::config::DatabaseUrl::parse(migration_url.as_str()).unwrap())
        .await
        .expect("migrate the disposable PostgreSQL test database");
    let worker = PgPool::connect_with(role("sw_worker")).await?;
    let web = PgPool::connect_with(role("sw_web")).await?;
    let published =
        parse_repository(&gzip_archive("example-1:2.0-3.1/desc", VALID_DESC), "core").unwrap();
    let stamp = OffsetDateTime::now_utc();
    publish(&worker, stamp, &published).await?;
    assert_eq!(
        query_scalar::<_, String>("SELECT version FROM catalog.arch_repository_current")
            .fetch_one(&web)
            .await?,
        "1:2.0-3.1"
    );

    let mut replacement = BTreeMap::new();
    replacement.insert(
        "replacement".into(),
        Package {
            version: "9.1-3".into(),
            repository: "extra",
        },
    );
    assert!(matches!(
        publish(&worker, stamp - TimeDuration::minutes(1), &replacement).await,
        Err(Error::Stale)
    ));
    assert_eq!(
        query_scalar::<_, String>("SELECT version FROM catalog.arch_repository_current")
            .fetch_one(&web)
            .await?,
        "1:2.0-3.1"
    );

    publish(&worker, stamp + TimeDuration::seconds(1), &replacement).await?;
    let names: Vec<String> = query_scalar("SELECT name FROM catalog.arch_repository_current")
        .fetch_all(&web)
        .await?;
    assert_eq!(names, ["replacement"]);

    query(
        "UPDATE catalog.source_state SET watermark = now() - interval '25 hours' WHERE source = $1",
    )
    .bind(SOURCE)
    .execute(&worker)
    .await?;
    let count: i64 = query_scalar("SELECT count(*) FROM catalog.arch_repository_current")
        .fetch_one(&web)
        .await?;
    assert_eq!(count, 0);
    publish(&worker, stamp + TimeDuration::seconds(1), &replacement).await?;

    query("UPDATE catalog.source_state SET status = 'unavailable' WHERE source = $1")
        .bind(SOURCE)
        .execute(&worker)
        .await?;
    let count: i64 = query_scalar("SELECT count(*) FROM catalog.arch_repository_current")
        .fetch_one(&web)
        .await?;
    assert_eq!(count, 0);
    worker.close().await;
    web.close().await;
    Ok(())
}
