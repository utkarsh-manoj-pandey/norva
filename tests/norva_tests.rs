// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: tests/norva_tests.rs
// Description: Comprehensive test suite for NORVA privacy subsystems & databases.
// ============================================================================

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

// Test directory setup
fn get_test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("norva_test").join(name);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn test_history_sqlite_database() {
    let dir = get_test_dir("history");
    let db_path = dir.join("history.db");

    let history_db = norva::db::history_db::HistoryDatabase::new(&db_path, false)
        .expect("History DB initialization failed");

    // 1. Record regular page visit
    history_db
        .record_visit("https://rust-lang.org", "Rust Language", None, None)
        .expect("Failed to record visit");

    // 2. Record search visit
    history_db
        .record_visit(
            "https://duckduckgo.com/?q=privacy+browser",
            "DuckDuckGo Search",
            Some("privacy browser"),
            Some("DuckDuckGo"),
        )
        .expect("Failed to record search visit");

    // 3. Sequential deduplication: visiting same URL increments count
    history_db
        .record_visit("https://rust-lang.org", "Rust Language Home", None, None)
        .expect("Failed to re-record visit");

    let recent = history_db.get_recent(10).expect("Failed to get recent");
    assert_eq!(recent.len(), 2);

    let rust_entry = recent.iter().find(|e| e.url == "https://rust-lang.org").unwrap();
    assert_eq!(rust_entry.visit_count, 2);

    let ddg_entry = recent.iter().find(|e| e.url.contains("duckduckgo")).unwrap();
    assert_eq!(ddg_entry.search_query.as_deref(), Some("privacy browser"));
    assert_eq!(ddg_entry.search_engine.as_deref(), Some("DuckDuckGo"));

    // 4. Test history search
    let search_results = history_db.search("privacy", 10).expect("Search failed");
    assert_eq!(search_results.len(), 1);

    // 5. Test stats
    let stats = history_db.get_stats().expect("Stats failed");
    assert_eq!(stats.total_entries, 2);
    assert_eq!(stats.total_searches, 1);

    // 6. Test clear all
    history_db.clear_all().expect("Clear failed");
    let after_clear = history_db.get_recent(10).unwrap();
    assert_eq!(after_clear.len(), 0);
}

#[test]
fn test_permissions_hardware_and_location_database() {
    let dir = get_test_dir("permissions");
    let db_path = dir.join("permissions.db");

    let perm_db = norva::db::permissions_db::PermissionsDatabase::new(&db_path)
        .expect("Permissions DB initialization failed");

    // Default policy should be None for new domain
    let policy = perm_db.get_domain_policy("meet.google.com").unwrap();
    assert!(policy.is_none());

    // Set hardware permissions: Allow Camera & Microphone, Block Location
    perm_db
        .set_policy(
            "meet.google.com",
            norva::db::permissions_db::PermissionPolicy::Allow,
            norva::db::permissions_db::PermissionPolicy::Allow,
            norva::db::permissions_db::PermissionPolicy::Block,
        )
        .expect("Failed to set permission policy");

    let saved = perm_db.get_domain_policy("meet.google.com").unwrap().unwrap();
    assert_eq!(saved.camera, norva::db::permissions_db::PermissionPolicy::Allow);
    assert_eq!(saved.microphone, norva::db::permissions_db::PermissionPolicy::Allow);
    assert_eq!(saved.location, norva::db::permissions_db::PermissionPolicy::Block);

    // Log audit events
    perm_db
        .log_audit("meet.google.com", "camera", "allowed")
        .expect("Failed to log audit");
    perm_db
        .log_audit("meet.google.com", "location", "blocked")
        .expect("Failed to log audit");

    let audits = perm_db.get_recent_audits(10).unwrap();
    assert_eq!(audits.len(), 2);
    assert_eq!(audits[0].decision, "blocked");
    assert_eq!(audits[1].decision, "allowed");
}

#[test]
fn test_privacy_shields_and_adblock_engine() {
    let dir = get_test_dir("shields");
    let db_path = dir.join("shields.db");

    let shields_db = Arc::new(
        norva::db::shields_db::ShieldsDatabase::new(&db_path)
            .expect("Shields DB initialization failed"),
    );

    let adblock = norva::privacy::adblocker::AdBlockEngine::new(shields_db.clone());

    // 1. Test advertising network blocking
    let action_ad = adblock.evaluate_url("https://doubleclick.net/ad/serve.js");
    match action_ad {
        norva::privacy::adblocker::FilterAction::Block { category, domain } => {
            assert_eq!(category, norva::db::shields_db::BlockCategory::Ad);
            assert_eq!(domain, "doubleclick.net");
        }
        _ => panic!("Expected doubleclick.net to be blocked"),
    }

    // 2. Test tracker telemetry blocking with subdomains (zero allocation decomposition)
    let action_tracker = adblock.evaluate_url("https://sub.analytics.google.com/collect");
    match action_tracker {
        norva::privacy::adblocker::FilterAction::Block { category, domain } => {
            assert_eq!(category, norva::db::shields_db::BlockCategory::Tracker);
            assert_eq!(domain, "sub.analytics.google.com");
        }
        _ => panic!("Expected sub.analytics.google.com to be blocked"),
    }

    // 3. Test URL parameter stripping (fbclid, gclid, utm_source, gbraid)
    let dirty_url = "https://example.com/article?utm_source=twitter&fbclid=IwAR123&gbraid=XYZ&keep=important";
    let action_sanitize = adblock.evaluate_url(dirty_url);
    match action_sanitize {
        norva::privacy::adblocker::FilterAction::SanitizeUrl(clean_url) => {
            assert!(!clean_url.contains("fbclid"));
            assert!(!clean_url.contains("utm_source"));
            assert!(!clean_url.contains("gbraid"));
            assert!(clean_url.contains("keep=important"));
        }
        _ => panic!("Expected URL tracking parameters to be stripped"),
    }

    // 4. Test safe URL allowance
    let action_safe = adblock.evaluate_url("https://wikipedia.org/wiki/Rust_(programming_language)");
    assert_eq!(action_safe, norva::privacy::adblocker::FilterAction::Allow);

    // 5. Verify metrics were logged to shields.db (instant atomic readout)
    let stats = shields_db.get_stats().expect("Stats query failed");
    assert!(stats.total_ads_blocked >= 1);
    assert!(stats.total_trackers_blocked >= 1);
    assert!(stats.total_params_stripped >= 1);
    assert!(stats.estimated_bandwidth_saved_kb > 0);
}

#[test]
fn test_search_engines_and_query_router() {
    let dir = get_test_dir("settings");
    let db_path = dir.join("settings.db");

    let settings_db = Arc::new(
        norva::db::settings_db::SettingsDatabase::new(&db_path)
            .expect("Settings DB initialization failed"),
    );

    let router = norva::search::query_router::QueryRouter::new(settings_db.clone());

    // 1. Google bang (!g)
    let target_g = router.resolve("!g quantum computing");
    match target_g {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "Google Search");
            assert_eq!(query, "quantum computing");
            assert!(target_url.contains("google.com/search?q=quantum+computing"));
        }
        _ => panic!("Expected Google Search target"),
    }

    // 2. GitHub bang (!gh)
    let target_gh = router.resolve("!gh norva browser");
    match target_gh {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "GitHub");
            assert_eq!(query, "norva browser");
            assert!(target_url.contains("github.com/search?q=norva+browser"));
        }
        _ => panic!("Expected GitHub target"),
    }

    // 3. Wikipedia bang (!w)
    let target_w = router.resolve("!w artificial intelligence");
    match target_w {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "Wikipedia");
            assert_eq!(query, "artificial intelligence");
            assert!(target_url.contains("wikipedia.org/wiki/Special:Search?search=artificial+intelligence"));
        }
        _ => panic!("Expected Wikipedia target"),
    }

    // 4. DuckDuckGo bang (!ddg)
    let target_ddg = router.resolve("!ddg zero knowledge proofs");
    match target_ddg {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "DuckDuckGo");
            assert_eq!(query, "zero knowledge proofs");
            assert!(target_url.contains("duckduckgo.com/?q=zero+knowledge+proofs"));
        }
        _ => panic!("Expected DuckDuckGo target"),
    }

    // 5. Ahmia (.onion Tor Search) bang (!ahmia / !onion)
    let target_ahmia = router.resolve("!ahmia secure mail directory");
    match target_ahmia {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "Ahmia (Tor .onion Search)");
            assert_eq!(query, "secure mail directory");
            assert!(target_url.contains("ahmia.fi/search/?q=secure+mail+directory"));
        }
        _ => panic!("Expected Ahmia target"),
    }

    // 6. Direct URL navigation
    let target_url = router.resolve("https://example.com");
    assert_eq!(
        target_url,
        norva::search::query_router::ResolvedTarget::DirectUrl("https://example.com".to_string())
    );

    let target_bare_domain = router.resolve("rust-lang.org");
    assert_eq!(
        target_bare_domain,
        norva::search::query_router::ResolvedTarget::DirectUrl("https://rust-lang.org".to_string())
    );

    // 7. Internal NORVA pages
    let target_internal = router.resolve("norva://shields");
    assert_eq!(
        target_internal,
        norva::search::query_router::ResolvedTarget::InternalPage("norva://shields".to_string())
    );

    // 8. Brave search bang (!brave) with `{}` template
    let target_brave = router.resolve("!brave rust async");
    match target_brave {
        norva::search::query_router::ResolvedTarget::Search { engine_name, query, target_url } => {
            assert_eq!(engine_name, "Brave Search");
            assert_eq!(query, "rust async");
            assert_eq!(target_url, "https://search.brave.com/search?q=rust+async");
        }
        _ => panic!("Expected Brave Search target"),
    }

    // 9. Default search query without bang replaces query correctly
    let target_default = router.resolve("norva privacy browser");
    match target_default {
        norva::search::query_router::ResolvedTarget::Search { query, target_url, .. } => {
            assert_eq!(query, "norva privacy browser");
            assert!(target_url.contains("q=norva+privacy+browser"));
            assert!(!target_url.contains("{}"));
            assert!(!target_url.contains("{query}"));
        }
        _ => panic!("Expected default search target"),
    }

    // 10. Direct expand_search_template multi-format verification
    use norva::search::engine::expand_search_template;
    assert_eq!(
        expand_search_template("https://search.brave.com/search?q={}", "hello world"),
        "https://search.brave.com/search?q=hello+world"
    );
    assert_eq!(
        expand_search_template("https://duckduckgo.com/?q={query}", "hello world"),
        "https://duckduckgo.com/?q=hello+world"
    );
    assert_eq!(
        expand_search_template("https://example.com/search?q=%s", "hello world"),
        "https://example.com/search?q=hello+world"
    );
    assert_eq!(
        expand_search_template("https://example.com/search", "hello world"),
        "https://example.com/search?q=hello+world"
    );
}

#[test]
fn theme_stylesheets_parse() {
    if gtk::init().is_err() {
        return;
    }
    use gtk::prelude::CssProviderExt;
    for dark in [true, false] {
        let css = norva::ui::theme::stylesheet(dark);
        gtk::CssProvider::new().load_from_data(css.as_bytes()).expect("theme CSS must parse");
    }
}

#[test]
fn test_bookmarks_database() {
    let dir = get_test_dir("bookmarks");
    let db_path = dir.join("bookmarks.db");

    let bm_db = norva::db::bookmarks_db::BookmarksDatabase::new(&db_path, false)
        .expect("Bookmarks DB initialization failed");

    // Default seeded bookmarks
    let all = bm_db.get_all().expect("Failed to get bookmarks");
    assert!(!all.is_empty());
    assert!(bm_db.is_bookmarked("https://duckduckgo.com").unwrap());

    // Add custom bookmark
    bm_db
        .add_bookmark("https://norva-browser.org", "NORVA Home", "🛡️", "Privacy")
        .expect("Failed to add bookmark");

    assert!(bm_db.is_bookmarked("https://norva-browser.org").unwrap());

    // Search bookmark
    let results = bm_db.search("norva-browser").expect("Search failed");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "NORVA Home");

    // Delete bookmark
    bm_db.delete_by_url("https://norva-browser.org").expect("Delete failed");
    assert!(!bm_db.is_bookmarked("https://norva-browser.org").unwrap());
}

#[test]
fn test_downloads_database() {
    let dir = get_test_dir("downloads");
    let db_path = dir.join("downloads.db");

    let dl_db = norva::db::downloads_db::DownloadsDatabase::new(&db_path, false)
        .expect("Downloads DB initialization failed");

    let id = dl_db
        .record_download(
            "https://example.com/file.tar.gz",
            "file.tar.gz",
            "/home/user/Downloads/file.tar.gz",
            1048576,
            "completed",
        )
        .expect("Failed to record download");

    let recent = dl_db.get_recent(10).expect("Failed to get recent downloads");
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].filename, "file.tar.gz");
    assert_eq!(recent[0].file_size_bytes, 1048576);

    dl_db.delete_download(id).expect("Delete download failed");
    let after_del = dl_db.get_recent(10).unwrap();
    assert_eq!(after_del.len(), 0);
}

#[test]
fn test_passwords_database() {
    let dir = get_test_dir("passwords");
    let db_path = dir.join("passwords.db");

    let pwd_db = norva::db::passwords_db::PasswordsDatabase::new(&db_path, false)
        .expect("Passwords DB initialization failed");

    let id = pwd_db
        .save_credential("github.com", "norva_user", "super_secret_token", Some("Personal account"))
        .expect("Failed to save credential");

    let list = pwd_db.get_for_domain("github.com").expect("Failed to get credentials");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].username, "norva_user");
    assert_eq!(list[0].password, "super_secret_token");

    let search_res = pwd_db.search("norva_user").expect("Search failed");
    assert_eq!(search_res.len(), 1);

    pwd_db.delete(id).expect("Delete credential failed");
    let empty_list = pwd_db.get_for_domain("github.com").unwrap();
    assert_eq!(empty_list.len(), 0);
}

#[test]
fn bookmarks_file_round_trip_keeps_folders_and_drops_scripts() {
    let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><H3 PERSONAL_TOOLBAR_FOLDER="true">Bar</H3>
  <DL><p>
    <DT><A HREF="https://a.example/?x=1&amp;y=2" ADD_DATE="1">A &amp; B</A>
    <DT><H3>Work</H3>
    <DL><p><DT><A HREF="https://b.example/">B</A></DL><p>
    <DT><A HREF="javascript:alert(1)">Bookmarklet</A>
    <DT><A HREF="file:///etc/passwd">Local</A>
  </DL><p>
</DL><p>"#;
    let found = norva::bookmarks_io::parse(html);
    let summary: Vec<_> = found.iter().map(|i| (i.url.as_str(), i.title.as_str(), i.folder.as_str())).collect();
    assert_eq!(
        summary,
        [("https://a.example/?x=1&y=2", "A & B", ""), ("https://b.example/", "B", "Work")]
    );

    let entries: Vec<_> = found
        .into_iter()
        .map(|i| norva::db::BookmarkEntry {
            id: 0,
            url: i.url,
            title: i.title,
            icon: String::new(),
            folder: i.folder,
            created_at: String::new(),
            visit_count: 0,
        })
        .collect();
    let again = norva::bookmarks_io::parse(&norva::bookmarks_io::export(&entries));
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].title, "A & B");
    assert_eq!(again[1].folder, "Work");
}

#[test]
fn proxy_and_host_values_are_validated() {
    use norva::util::{is_host_name, is_proxy_uri};
    for good in ["socks5://127.0.0.1:9050", "http://proxy.lan:3128", "https://proxy.example"] {
        assert!(is_proxy_uri(good), "{good}");
    }
    for bad in ["", "127.0.0.1:9050", "file:///tmp/x", "socks5://", "http://p/path", "http://p/?q=1"] {
        assert!(!is_proxy_uri(bad), "{bad}");
    }
    assert!(is_host_name("example.com"));
    for bad in ["", "a,b", "a b", "a/b"] {
        assert!(!is_host_name(bad), "{bad}");
    }
}

#[test]
fn file_addresses_are_not_searched_for() {
    let dir = get_test_dir("file_urls");
    let settings = Arc::new(norva::db::settings_db::SettingsDatabase::new(&dir.join("s.db")).unwrap());
    let router = norva::search::query_router::QueryRouter::new(settings);
    assert_eq!(router.resolve("file:///tmp/a.html").into_url(), "file:///tmp/a.html");
    // A blank page is not a search query either.
    assert_eq!(router.resolve("about:blank").into_url(), "about:blank");
}
