//! Web embeds (`embeddable.rs`, the embed card in `display.rs`).
//! `fixtures/board/embed.json` is upstream's `getEmbedLink`,
//! `matchHostname` and `maybeParseEmbedSrc` run by Node on its own `URL`
//! (`fixtures/board/autoshape_gen.cjs`) for links of every rule and some
//! odd ones.
//!
//! - element/tests/embeddable.test.ts: all (YouTube timestamps, shorts, live,
//!   playlists, malformed times, Google Drive, Instagram).
//! - excalidraw/tests/embeddable.test.tsx: not ported (iframe activation and
//!   autoplay: we don't load pages).

mod board {
    use fdl_core::board::app_state::AppState;
    use fdl_core::board::display::{DisplayItem, Paint, RenderOpts, element_display};
    use fdl_core::board::embeddable::*;
    use fdl_core::board::new_element::{ElementOpts, new_embeddable_element, new_iframe_element};
    use fdl_core::board::scene::Scene;
    use fdl_core::board::text_measure::TestMeasure;
    use fdl_core::board::types::Element;
    use serde_json::Value;

    fn link(url: &str) -> EmbedLink { get_embed_link(Some(url)).unwrap() }

    #[test]
    fn get_embed_link_matches_upstream() {
        let fx: Value = serde_json::from_str(include_str!("fixtures/board/embed.json")).unwrap();
        for l in fx["links"].as_array().unwrap() {
            let url = l["url"].as_str().unwrap();
            let ours = get_embed_link(Some(url));
            assert_eq!(embeddable_url_validator(Some(url)), l["validated"].as_bool().unwrap(), "{url} validated");
            if !url.is_empty() { assert_eq!(parse_youtube_like_timestamp(url), l["timestamp"].as_u64().unwrap(), "{url} timestamp"); }
            let Some(e) = l["embed"].as_object() else { assert!(ours.is_none(), "{url}"); continue };
            let ours = ours.unwrap_or_else(|| panic!("{url}"));
            assert_eq!(ours.link.as_deref(), e["link"].as_str(), "{url}");
            assert_eq!(ours.intrinsic_size, (e["intrinsicSize"]["w"].as_f64().unwrap(), e["intrinsicSize"]["h"].as_f64().unwrap()), "{url}");
            let ty = match ours.ty { EmbedType::Video => "video", EmbedType::Generic => "generic", EmbedType::Document => "document" };
            assert_eq!(ty, e["type"], "{url}");
            assert_eq!(ours.error, e["error"].as_bool().unwrap(), "{url}");
            assert_eq!(ours.allow_same_origin, e["allowSameOrigin"].as_bool().unwrap(), "{url}");
        }
        for c in fx["codes"].as_array().unwrap() {
            assert_eq!(maybe_parse_embed_src(c["code"].as_str().unwrap()), c["src"].as_str().unwrap());
        }
    }

    // ---- embeddable.test.ts

    #[test]
    fn youtube_timestamps() {
        for (url, start) in [("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90", 90), ("https://youtu.be/dQw4w9WgXcQ?t=120", 120), ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&start=150", 150),
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s", 90), ("https://youtu.be/dQw4w9WgXcQ?t=2m45s", 165), ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s", 3723),
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=45s", 45), ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=5m", 300), ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=2h", 7200)] {
            let l = link(url);
            assert_eq!(l.ty, EmbedType::Video);
            assert!(l.link.unwrap().contains(&format!("start={start}")), "{url}");
        }
        for url in ["https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://youtu.be/dQw4w9WgXcQ", "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=abc", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=0"] {
            let l = link(url);
            assert_eq!(l.ty, EmbedType::Video);
            assert!(!l.link.unwrap().contains("start="), "{url}");
        }
        let shorts = link("https://www.youtube.com/shorts/dQw4w9WgXcQ?t=30");
        assert!(shorts.link.unwrap().contains("start=30"));
        assert_eq!(shorts.intrinsic_size, (315., 560.));
        assert_eq!(link("https://www.youtube.com/live/dQw4w9WgXcQ?si=abc&t=30").link.unwrap(), "https://www.youtube.com/embed/dQw4w9WgXcQ?enablejsapi=1&start=30");
        let pl = link("https://www.youtube.com/playlist?list=PLrAXtmRdnEQy1KbG5lbfgQ0-PKQY6FKYZ&t=60").link.unwrap();
        assert!(pl.contains("start=60") && pl.contains("list=PLrAXtmRdnEQy1KbG5lbfgQ0-PKQY6FKYZ"));
        let other = link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90&feature=youtu.be&list=PLtest").link.unwrap();
        assert!(other.contains("start=90") && other.contains("enablejsapi=1"));
    }

    #[test]
    fn google_drive_videos() {
        for url in ["https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz123456/view?usp=sharing", "https://drive.google.com/open?id=1AbCdEfGhIjKlMnOpQrStUvWxYz123456",
            "https://drive.google.com/uc?export=download&id=1AbCdEfGhIjKlMnOpQrStUvWxYz123456"] {
            let l = link(url);
            assert_eq!((l.ty, l.intrinsic_size), (EmbedType::Video, (560., 315.)));
            assert_eq!(l.link.unwrap(), "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz123456/preview");
        }
        let base = "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz123456";
        assert_eq!(link(&format!("{base}/view?resourcekey=0-abcdef123456")).link.unwrap(), format!("{base}/preview?resourcekey=0-abcdef123456"));
        assert_eq!(link(&format!("{base}/view?t=9")).link.unwrap(), format!("{base}/preview?t=9"));
        assert_eq!(link(&format!("{base}/view?resourcekey=0-abcdef123456&t=9")).link.unwrap(), format!("{base}/preview?resourcekey=0-abcdef123456&t=9"));
        assert!(embeddable_url_validator(Some(&format!("{base}/view"))));
    }

    #[test]
    fn instagram() {
        for (url, want) in [("https://www.instagram.com/p/BsOGulcndj-/", "https://www.instagram.com/p/BsOGulcndj-/embed/"),
            ("https://instagram.com/reel/DSu-vbYDDlf/?igsh=MWQ1ZGUxMzBkMA==", "https://www.instagram.com/reel/DSu-vbYDDlf/embed/"),
            ("https://www.instagram.com/reels/DSu-vbYDDlf/", "https://www.instagram.com/reel/DSu-vbYDDlf/embed/"),
            ("https://www.instagram.com/world_record_egg/p/BsOGulcndj-/", "https://www.instagram.com/p/BsOGulcndj-/embed/")] {
            assert!(embeddable_url_validator(Some(url)));
            let l = link(url);
            assert_eq!((l.ty, l.link.unwrap().as_str()), (EmbedType::Generic, want));
        }
    }

    // ---- ours

    #[test]
    fn pasted_urls_embed_when_every_line_can() {
        assert_eq!(embeddable_urls_from_paste("https://youtu.be/abc\n\n https://vimeo.com/123 ", false), vec!["https://youtu.be/abc", "https://vimeo.com/123"]);
        assert!(embeddable_urls_from_paste("https://youtu.be/abc\nhello", false).is_empty());
        assert!(embeddable_urls_from_paste("https://example.com/", false).is_empty());
        assert!(embeddable_urls_from_paste("https://youtu.be/abc", true).is_empty());
        // an embed code with its loader script on the next line
        let code = "<blockquote class=\"twitter-tweet\"><a href=\"https://twitter.com/u/status/1\">x</a></blockquote>\n<script async src=\"https://platform.twitter.com/widgets.js\"></script>";
        assert_eq!(embeddable_urls_from_paste(code, false), vec!["https://twitter.com/u/status/1"]);
    }

    #[test]
    fn a_new_embed_takes_the_links_size() {
        let (e, err) = new_embeddable_for_link("https://www.youtube.com/watch?v=abc", 10., 20., &AppState::default()).unwrap();
        assert!(!err);
        assert_eq!((e.x, e.y, e.width, e.height), (10., 20., 560., 315.));
        assert_eq!((e.stroke_color.as_str(), e.background_color.as_str()), ("transparent", "transparent"));
        assert!(e.is_embeddable() && e.link.as_deref() == Some("https://www.youtube.com/watch?v=abc"));
        assert!(new_embeddable_for_link("https://vimeo.com/a/b", 0., 0., &AppState::default()).unwrap().1);
    }

    fn embed(w: f64, h: f64, link: Option<&str>) -> Element {
        new_embeddable_element(ElementOpts { width: w, height: h, link: link.map(str::to_string), stroke_color: "transparent".into(), background_color: "transparent".into(), ..ElementOpts::at(0., 0.) })
    }

    #[test]
    fn setting_an_embeds_link() {
        let e = embed(400., 400., None);
        let a = AppState::default();
        // a video takes its aspect ratio (the longer side kept)
        let (r, t) = action_set_embed_link(std::slice::from_ref(&e), &a, &e.id, " https://youtu.be/abc ");
        let n = &r.elements.unwrap()[0];
        assert_eq!((n.link.as_deref(), n.width, n.height, t), (Some("https://youtu.be/abc"), 400. * 560. / 315., 400., None));
        // not allowed: set, with a toast, the box as it was
        let (r, t) = action_set_embed_link(std::slice::from_ref(&e), &a, &e.id, "https://example.com");
        let n = &r.elements.unwrap()[0];
        assert_eq!((n.link.as_deref(), n.width, t), (Some("https://example.com"), 400., Some(EmbedToast::UnableToEmbed)));
        let (r, t) = action_set_embed_link(std::slice::from_ref(&e), &a, &e.id, "https://vimeo.com/x/y");
        assert_eq!(t, Some(EmbedToast::UnrecognizedLinkFormat));
        assert!(r.elements.is_some());
        let (r, _) = action_set_embed_link(std::slice::from_ref(&e), &a, &e.id, "");
        assert_eq!(r.elements.unwrap()[0].link, None);
    }

    fn texts(e: &Element) -> Vec<String> {
        let d = element_display(e, &Scene::default(), &TestMeasure, &RenderOpts::default()).unwrap();
        d.items.iter().filter_map(|i| if let DisplayItem::Text(t) = i { Some(t.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")) } else { None }).collect()
    }

    #[test]
    fn allowed_embeds_are_cards() {
        let e = embed(560., 315., Some("https://www.youtube.com/watch?v=abc"));
        assert!(shows_card(&e));
        assert_eq!(card_text(&e), ("YouTube".into(), Some("youtube.com/watch?v=abc".into()), CardIcon::Video));
        let d = element_display(&e, &Scene::default(), &TestMeasure, &RenderOpts::default()).unwrap();
        // the face in the theme's neutrals, no grey placeholder
        assert!(matches!(&d.items[0], DisplayItem::Path { fill: Some(f), .. } if f.paint == Paint::Neutral(fdl_core::board::display::Neutral::Surface)));
        assert_eq!(texts(&e), vec!["YouTube".to_string(), "youtube.com/watch?v=abc".into()]);
        // the center third opens it
        assert!(is_iframe_like_element_center(&e, [280., 150.]) && !is_iframe_like_element_center(&e, [20., 20.]));
        assert_eq!(link_to_open(&e).as_deref(), Some("https://www.youtube.com/watch?v=abc"));
        let f = new_iframe_element(ElementOpts { width: 300., height: 200., ..ElementOpts::at(0., 0.) });
        assert!(shows_card(&f) && link_to_open(&f).is_none());
        assert_eq!(texts(&f), vec!["IFrame element".to_string()]);
    }

    #[test]
    fn other_embeds_keep_upstreams_placeholder() {
        let e = embed(300., 200., Some("https://example.com/x"));
        assert!(!shows_card(&e) && link_to_open(&e).is_none());
        assert_eq!(texts(&e), vec!["https://example.com/x".to_string()]);
        assert_eq!(texts(&embed(300., 200., None)), vec!["Empty Web-Embed".to_string()]);
    }

    #[test]
    fn urls_parse_as_the_rules_read_them() {
        let u = Url::parse("HTTPS://User:pw@WWW.Example.com:8080/a/b?x=1&t=1%32+3#frag").unwrap();
        assert_eq!((u.scheme.as_str(), u.hostname.as_str(), u.pathname.as_str()), ("https", "www.example.com", "/a/b"));
        assert_eq!(u.param("t").as_deref(), Some("12 3"));
        assert!(Url::parse("not a url").is_none() && Url::parse("https://").is_none());
        assert_eq!(encode_uri_component("a b/c?é"), "a%20b%2Fc%3F%C3%A9");
    }

    #[test]
    fn embeds_iframes_and_magic_frames_round_trip() {
        use fdl_core::board::json::serialize_as_json;
        use fdl_core::board::new_element::new_magic_frame_element;
        use fdl_core::board::restore::{RestoreOpts, load_file};
        use std::collections::BTreeMap;
        let mut e = embed(560., 315., Some("https://youtu.be/abc"));
        e.extra.insert("validated".into(), serde_json::json!(true));
        let f = new_iframe_element(ElementOpts { width: 300., height: 200., custom_data: Some(serde_json::json!({"generationData": {"status": "done", "html": "<p>hi</p>"}})), ..ElementOpts::at(600., 0.) });
        let m = new_magic_frame_element(ElementOpts { width: 400., height: 300., ..ElementOpts::at(0., 400.) }, Some("Mock".into()));
        let els = vec![e, f, m];
        let a = AppState::default().for_export();
        let written = serialize_as_json(&els, &a, &BTreeMap::new(), "https://excalidraw.com");
        // the first load repairs indices and versions; from there it stays as written
        let back = load_file(&written, &RestoreOpts::load()).unwrap();
        let written = serialize_as_json(&back.elements, &back.app_state, &back.files, "https://excalidraw.com");
        let back = load_file(&written, &RestoreOpts::load()).unwrap();
        assert_eq!(serialize_as_json(&back.elements, &back.app_state, &back.files, "https://excalidraw.com"), written);
        assert_eq!(back.elements[0].extra.get("validated"), Some(&serde_json::json!(true)));
        assert_eq!(back.elements[1].custom_data.as_ref().unwrap()["generationData"]["html"], "<p>hi</p>");
        assert!(back.elements[2].is_magic_frame() && back.elements[2].frame_name() == Some("Mock"));
        // each paints: the card, the iframe's card, the frame
        for el in &back.elements { assert!(!element_display(el, &Scene::default(), &TestMeasure, &RenderOpts::default()).unwrap().items.is_empty()); }
    }
}
