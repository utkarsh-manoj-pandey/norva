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
    // Build a list exceeding MAX_RULES_PER_FILTER (40,000) so `shield-ads-*` splits
    // across multiple WebKit filter objects and proves exceptions work on chunk 0.
    let mut rules_text = String::from(
        "||early-allowed.example^\n\
         ||blocked-early.example^\n\
         ||override-allow.example^\n\
         ||ads.example.com^$third-party\n\
         ||cdn.tracker.test/beacon/*$script,domain=news.example|blog.example\n\
         @@||early-allowed.example^\n\
         @@||override-allow.example^\n\
         @@||doc-exempt.example^$document\n\
         0.0.0.0 hosts-ad.example\n\
         ##.global-ad-slot\n\
         ##.cookie-wall\n\
         good.example#@#.cookie-wall\n\
         news.example##.promo-box\n\
         ~good.example##.legacy-wall\n",
    );
    for i in 0..41_000 {
        rules_text.push_str(&format!("||filler-{i}.example^\n"));
    }
    let sample = dir.join("sample.txt");
    fs::write(&sample, &rules_text).unwrap();
    norva::privacy::filter_lists::import_local_file(&dir, "custom-sample", &sample).unwrap();
    db.upsert_filter_list("custom-sample", "Sample", "local", "ad", true).unwrap();

    let cfg = norva::privacy::adblocker::ShieldConfig {
        adblock_enabled: true,
        tracker_protection: true,
        cosmetic_filtering: true,
        shields_off: vec!["exempt.example".to_string()],
        custom_blocks: vec![
            "manual-block.example".to_string(),
            "override-allow.example".to_string(),
            "manual-allow.example".to_string(),
        ],
        custom_allows: vec!["manual-allow.example".to_string()],
    };
    let lists = db.get_filter_lists().unwrap();
    let (chunks, _) = norva::privacy::adblocker::build_filter_bundle(&dir, &cfg, &lists);
    let ad_chunk_count = chunks.iter().filter(|(n, _)| n.starts_with("shield-ads-")).count();
    assert!(ad_chunk_count >= 2, "expected >= 2 ad chunks, got {ad_chunk_count}");
    let expected = chunks.len();
    let chunk_keys: Vec<String> = chunks
        .iter()
        .map(|(name, json)| norva::privacy::filters::store_key(name, json))
        .collect();

    let compiled_out = Rc::new(RefCell::new(None));
    let started_normal: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let started_exempt: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let started_doc_exempt: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let cosmetic_good: Rc<RefCell<Option<(String, String)>>> = Rc::new(RefCell::new(None));
    let cosmetic_normal: Rc<RefCell<Option<(String, String)>>> = Rc::new(RefCell::new(None));
    let cosmetic_doc_exempt: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let cached_reload_ok = Rc::new(RefCell::new(false));

    let slot = compiled_out.clone();
    let normal_slot = started_normal.clone();
    let exempt_slot = started_exempt.clone();
    let doc_exempt_slot = started_doc_exempt.clone();
    let good_cos_slot = cosmetic_good.clone();
    let normal_cos_slot = cosmetic_normal.clone();
    let doc_cos_slot = cosmetic_doc_exempt.clone();
    let reload_slot = cached_reload_ok.clone();
    let dir_reload = dir.clone();

    norva::privacy::filters::load_or_compile_many(&dir, "shield-", chunks, move |compiled, errors| {
        let manager = UserContentManager::new();
        for f in &compiled {
            f.apply(&manager);
        }
        *slot.borrow_mut() = Some((compiled.len(), errors));

        let eval_display = |view: &WebView, selector: &str, out: Rc<RefCell<Option<String>>>, then: Box<dyn FnOnce()>| {
            let js = format!("getComputedStyle(document.querySelector('{selector}')).display");
            view.evaluate_javascript(&js, None, None, gtk::gio::Cancellable::NONE, move |res| {
                use javascriptcore::ValueExt;
                *out.borrow_mut() = res.ok().map(|v| v.to_str().to_string());
                then();
            });
        };

        // Phase 1: normal page (network blocking + chunk-0 `@@` + precedence + cosmetic).
        let view = WebView::builder().user_content_manager(&manager).build();
        let n = normal_slot.clone();
        view.connect_resource_load_started(move |_, _, req| {
            if let Some(uri) = req.uri() {
                n.borrow_mut().push(uri.to_string());
            }
        });
        let manager_2 = manager.clone();
        let e_slot = exempt_slot.clone();
        let d_slot = doc_exempt_slot.clone();
        let g_cos = good_cos_slot.clone();
        let n_cos = normal_cos_slot.clone();
        let d_cos = doc_cos_slot.clone();
        let r_slot = reload_slot.clone();
        let keys_reload = chunk_keys.clone();
        let dir_r = dir_reload.clone();
        let started_p1 = Rc::new(RefCell::new(false));
        let v1_ref = view.clone();
        view.connect_load_changed(move |v, ev| {
            if ev != LoadEvent::Finished || *started_p1.borrow() {
                return;
            }
            *started_p1.borrow_mut() = true;
            let a = Rc::new(RefCell::new(None));
            let b = Rc::new(RefCell::new(None));
            let (a_c, b_c, n_cos_c) = (a.clone(), b.clone(), n_cos.clone());
            let (manager_2, e_slot, d_slot, g_cos, d_cos, r_slot, keys_reload, dir_r) = (
                manager_2.clone(),
                e_slot.clone(),
                d_slot.clone(),
                g_cos.clone(),
                d_cos.clone(),
                r_slot.clone(),
                keys_reload.clone(),
                dir_r.clone(),
            );
            let v_inner = v.clone();
            eval_display(v, ".cookie-wall", a_c, Box::new(move || {
                eval_display(&v_inner, ".global-ad-slot", b_c, Box::new(move || {
                    *n_cos_c.borrow_mut() = Some((
                        a.borrow().clone().unwrap_or_default(),
                        b.borrow().clone().unwrap_or_default(),
                    ));

                    // Phase 2: shields_off site (`exempt.example`).
                    let view2 = WebView::builder().user_content_manager(&manager_2).build();
                    let e2 = e_slot.clone();
                    view2.connect_resource_load_started(move |_, _, req| {
                        if let Some(uri) = req.uri() {
                            e2.borrow_mut().push(uri.to_string());
                        }
                    });
                    let manager_3 = manager_2.clone();
                    let started_p2 = Rc::new(RefCell::new(false));
                    view2.connect_load_changed(move |_, ev2| {
                        if ev2 != LoadEvent::Finished || *started_p2.borrow() {
                            return;
                        }
                        *started_p2.borrow_mut() = true;

                        // Phase 3: cross-category `$document` exemption (`doc-exempt.example`).
                        let view3 = WebView::builder().user_content_manager(&manager_3).build();
                        let d3 = d_slot.clone();
                        view3.connect_resource_load_started(move |_, _, req| {
                            if let Some(uri) = req.uri() {
                                d3.borrow_mut().push(uri.to_string());
                            }
                        });
                        let manager_4 = manager_3.clone();
                        let g_cos = g_cos.clone();
                        let d_cos = d_cos.clone();
                        let r_slot = r_slot.clone();
                        let keys_reload = keys_reload.clone();
                        let dir_r = dir_r.clone();
                        let started_p3 = Rc::new(RefCell::new(false));
                        view3.connect_load_changed(move |v3, ev3| {
                            if ev3 != LoadEvent::Finished || *started_p3.borrow() {
                                return;
                            }
                            *started_p3.borrow_mut() = true;
                            let d_cos_c = d_cos.clone();
                            let manager_4 = manager_4.clone();
                            let g_cos = g_cos.clone();
                            let r_slot = r_slot.clone();
                            let keys_reload = keys_reload.clone();
                            let dir_r = dir_r.clone();
                            eval_display(v3, ".global-ad-slot", d_cos_c, Box::new(move || {
                                // Phase 4: selective `#@#` exemption (`good.example`).
                                let view4 = WebView::builder().user_content_manager(&manager_4).build();
                                let started_p4 = Rc::new(RefCell::new(false));
                                let g_cos = g_cos.clone();
                                let r_slot = r_slot.clone();
                                let keys_reload = keys_reload.clone();
                                let dir_r = dir_r.clone();
                                view4.connect_load_changed(move |v4, ev4| {
                                    if ev4 != LoadEvent::Finished || *started_p4.borrow() {
                                        return;
                                    }
                                    *started_p4.borrow_mut() = true;
                                    let ga = Rc::new(RefCell::new(None));
                                    let gb = Rc::new(RefCell::new(None));
                                    let (ga_c, gb_c) = (ga.clone(), gb.clone());
                                    let v4_inner = v4.clone();
                                    let g_cos = g_cos.clone();
                                    let r_slot = r_slot.clone();
                                    let keys_reload = keys_reload.clone();
                                    let dir_r = dir_r.clone();
                                    eval_display(v4, ".cookie-wall", ga_c, Box::new(move || {
                                        eval_display(&v4_inner, ".global-ad-slot", gb_c, Box::new(move || {
                                            *g_cos.borrow_mut() = Some((
                                                ga.borrow().clone().unwrap_or_default(),
                                                gb.borrow().clone().unwrap_or_default(),
                                            ));
                                            // Verify fast-path disk reload of compiled chunks.
                                            let r_slot = r_slot.clone();
                                            let want = keys_reload.len();
                                            norva::privacy::filters::load_existing_many(
                                                &dir_r,
                                                keys_reload,
                                                move |res| {
                                                    *r_slot.borrow_mut() =
                                                        res.is_ok_and(|filters| filters.len() == want);
                                                    gtk::main_quit();
                                                },
                                            );
                                        }));
                                    }));
                                });
                                view4.load_html(
                                    "<html><body>\
                                     <div class='cookie-wall'>consent</div>\
                                     <div class='global-ad-slot'>ad</div>\
                                     </body></html>",
                                    Some("https://good.example/"),
                                );
                                std::mem::forget(view4);
                            }));
                        });
                        view3.load_html(
                            "<html><body>\
                             <img src='https://doubleclick.net/pixel.png'>\
                             <img src='https://analytics.google.com/collect.gif'>\
                             <div class='global-ad-slot'>ad</div>\
                             </body></html>",
                            Some("https://doc-exempt.example/"),
                        );
                        std::mem::forget(view3);
                    });
                    view2.load_html(
                        "<html><body><img src='https://doubleclick.net/pixel.png'></body></html>",
                        Some("https://exempt.example/"),
                    );
                    std::mem::forget(view2);
                }));
            }));
            let _ = &v1_ref;
        });
        view.load_html(
            "<html><body>\
             <img src='https://early-allowed.example/ok.png'>\
             <img src='https://blocked-early.example/no.png'>\
             <img src='https://override-allow.example/no.png'>\
             <img src='https://doubleclick.net/pixel.png'>\
             <img src='https://hosts-ad.example/a.png'>\
             <img src='https://manual-block.example/x.png'>\
             <img src='https://manual-allow.example/y.png'>\
             <img src='https://ok.example/z.png'>\
             <div class='cookie-wall'>consent</div>\
             <div class='global-ad-slot'>ad</div>\
             </body></html>",
            Some("https://page.example/"),
        );
        std::mem::forget(view);
    });
    gtk::glib::timeout_add_seconds_local_once(30, gtk::main_quit);
    gtk::main();

    let (count, errors) = compiled_out.borrow_mut().take().expect("filter compilation timed out");
    assert!(errors.is_empty(), "WebKit rejected filter rules: {errors:?}");
    assert_eq!(count, expected);
    assert!(*cached_reload_ok.borrow(), "load_existing_many failed on compiled chunks");

    let normal = started_normal.borrow();
    // Blocked resources (including chunk 0 & custom block over list `@@`) must not start.
    assert!(!normal.iter().any(|u| u.contains("blocked-early.example")), "blocked-early was not blocked: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("override-allow.example")), "custom block failed to beat list @@: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("doubleclick.net")), "doubleclick was not blocked: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("hosts-ad.example")), "hosts-ad was not blocked: {normal:?}");
    assert!(!normal.iter().any(|u| u.contains("manual-block.example")), "manual-block was not blocked: {normal:?}");
    // Chunk-0 `@@` allow, `custom_allow` over `custom_block`, and benign hosts must still load.
    assert!(normal.iter().any(|u| u.contains("early-allowed.example")), "chunk-0 @@ allow failed: {normal:?}");
    assert!(normal.iter().any(|u| u.contains("manual-allow.example")), "custom allow failed to beat custom block: {normal:?}");
    assert!(normal.iter().any(|u| u.contains("ok.example")), "ok.example was blocked: {normal:?}");

    let exempt = started_exempt.borrow();
    assert!(exempt.iter().any(|u| u.contains("doubleclick.net")), "exempt.example override failed: {exempt:?}");

    let doc_exempt = started_doc_exempt.borrow();
    assert!(doc_exempt.iter().any(|u| u.contains("doubleclick.net")), "doc-exempt ad override failed: {doc_exempt:?}");
    assert!(doc_exempt.iter().any(|u| u.contains("analytics.google.com")), "doc-exempt tracker override failed: {doc_exempt:?}");
    assert_ne!(cosmetic_doc_exempt.borrow().as_deref(), Some("none"), "doc-exempt cosmetic override failed");

    let (normal_cookie, normal_ad) = cosmetic_normal.borrow().clone().expect("normal cosmetic check");
    assert_eq!(normal_cookie, "none", "cookie-wall should be hidden on page.example");
    assert_eq!(normal_ad, "none", "global-ad-slot should be hidden on page.example");

    let (good_cookie, good_ad) = cosmetic_good.borrow().clone().expect("good.example cosmetic check");
    assert_ne!(good_cookie, "none", "#@# should unhide .cookie-wall on good.example");
    assert_eq!(good_ad, "none", "#@# must NOT disable unrelated .global-ad-slot on good.example");
}
