// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: tests/webkit_filters.rs
// Description: Integration test compiling and enforcing generated content
//              rules inside a real WebKitGTK UserContentFilterStore.
// ============================================================================

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use webkit2gtk::{LoadEvent, URIRequestExt, UserContentManager, WebView, WebViewExt};

#[test]
fn webkit_compiles_and_blocks_with_generated_shield_bundle() {
    if gtk::init().is_err() {
        return;
    }

    let dir = std::env::temp_dir().join("norva_test").join("webkit_filter_compile");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);

    let db = norva::db::shields_db::ShieldsDatabase::new(&dir.join("shields.db")).unwrap();
    let sample = dir.join("sample.txt");
    fs::write(
        &sample,
        "||ads.example.com^$third-party\n\
         ||cdn.tracker.test/beacon/*$script,domain=news.example|blog.example\n\
         @@||safe.example.com^\n\
         @@||trusted.example^$document\n\
         0.0.0.0 hosts-ad.example\n\
         ##.global-ad-slot\n\
         news.example##.promo-box\n\
         ~good.example##.cookie-wall\n",
    )
    .unwrap();
    norva::privacy::filter_lists::import_local_file(&dir, "custom-sample", &sample).unwrap();
    db.upsert_filter_list("custom-sample", "Sample", "local", "ad", true).unwrap();

    let cfg = norva::privacy::adblocker::ShieldConfig {
        adblock_enabled: true,
        tracker_protection: true,
        cosmetic_filtering: true,
        shields_off: vec!["exempt.example".to_string()],
        custom_blocks: vec!["manual-block.example".to_string()],
        custom_allows: vec!["manual-allow.example".to_string()],
    };
    let (chunks, _) = norva::privacy::adblocker::build_filter_bundle(&dir, &cfg, &db.get_filter_lists().unwrap());
    let expected = chunks.len();

    let compiled_out = Rc::new(RefCell::new(None));
    let started_normal: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let started_exempt: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let slot = compiled_out.clone();
    let normal_slot = started_normal.clone();
    let exempt_slot = started_exempt.clone();

    norva::privacy::filters::load_or_compile_many(&dir, "shield-", chunks, move |compiled, errors| {
        let manager = UserContentManager::new();
        for f in &compiled {
            f.apply(&manager);
        }
        *slot.borrow_mut() = Some((compiled.len(), errors));

        let view = WebView::builder().user_content_manager(&manager).build();
        let n = normal_slot.clone();
        view.connect_resource_load_started(move |_, _, req| {
            if let Some(uri) = req.uri() {
                n.borrow_mut().push(uri.to_string());
            }
        });
        let phase = Rc::new(RefCell::new(0u8));
        let p = phase.clone();
        let e = exempt_slot.clone();
        let view_ref = view.clone();
        view.connect_load_changed(move |_, ev| {
            if ev == LoadEvent::Finished {
                let step = *p.borrow();
                if step == 0 {
                    *p.borrow_mut() = 1;
                    let view2 = WebView::builder().user_content_manager(&manager).build();
                    let e2 = e.clone();
                    view2.connect_resource_load_started(move |_, _, req| {
                        if let Some(uri) = req.uri() {
                            e2.borrow_mut().push(uri.to_string());
                        }
                    });
                    view2.connect_load_changed(|_, ev2| {
                        if ev2 == LoadEvent::Finished {
                            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(200), gtk::main_quit);
                        }
                    });
                    view2.load_html(
                        "<html><body><img src='https://doubleclick.net/pixel.png'></body></html>",
                        Some("https://exempt.example/"),
                    );
                    std::mem::forget(view2);
                }
            }
            let _ = &view_ref;
        });
        view.load_html(
            "<html><body>\
             <img src='https://doubleclick.net/pixel.png'>\
             <img src='https://hosts-ad.example/a.png'>\
             <img src='https://manual-block.example/x.png'>\
             <img src='https://manual-allow.example/y.png'>\
             <img src='https://ok.example/z.png'>\
             </body></html>",
            Some("https://page.example/"),
        );
        std::mem::forget(view);
    });
    gtk::glib::timeout_add_seconds_local_once(15, gtk::main_quit);
    gtk::main();

    let (count, errors) = compiled_out.borrow_mut().take().expect("filter compilation timed out");
    assert!(errors.is_empty(), "WebKit rejected filter rules: {errors:?}");
    assert_eq!(count, expected);

    let normal = started_normal.borrow();
    // Blocked resources must never even begin a load in WebKit.
    assert!(!normal.iter().any(|u| u.contains("doubleclick.net")), "doubleclick was not blocked: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("hosts-ad.example")), "hosts-ad was not blocked: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("manual-block.example")), "manual-block was not blocked: {normal:?}");
    // Unblocked and explicitly allowed resources must still attempt to load.
    assert!(normal.iter().any(|u| u.contains("manual-allow.example")), "manual-allow was blocked: {normal:?}");
    assert!(normal.iter().any(|u| u.contains("ok.example")), "ok.example was blocked: {normal:?}");

    let exempt = started_exempt.borrow();
    // Shields-off override must apply inside every chunk.
    assert!(exempt.iter().any(|u| u.contains("doubleclick.net")), "exempt.example override failed: {exempt:?}");
}
