//! Pasted spreadsheets as charts (`board::charts`): upstream Excalidraw's
//! `packages/excalidraw/charts.test.ts` and `tests/charts.test.tsx` @ 3a317b5
//! translated, case for case (`vi.spyOn(Math, "random")` returning 0 is a
//! seed whose color offset is 0). Measured with `TestMeasure`, upstream's
//! test measurements.

mod board {
    use fdl_core::board::charts::*;
    use fdl_core::board::consts::font_family;
    use fdl_core::board::text_measure::TestMeasure;
    use fdl_core::board::types::*;

    fn cells(rows: &[&[&str]]) -> Vec<Vec<String>> { rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect() }
    fn ser(t: &str, v: &[f64]) -> SpreadsheetSeries { SpreadsheetSeries { title: Some(t.into()), values: v.to_vec() } }
    fn sheet(title: &str, labels: &[&str], series: Vec<SpreadsheetSeries>) -> Spreadsheet {
        Spreadsheet { title: Some(title.into()), labels: Some(labels.iter().map(|s| s.to_string()).collect()), series }
    }
    fn render(ty: ChartType, s: &Spreadsheet, seed: Option<f64>) -> Vec<Element> { render_spreadsheet(&TestMeasure, ty, s, 0., 0., seed).unwrap() }
    fn texts(els: &[Element]) -> Vec<&Element> { els.iter().filter(|e| e.is_text()).collect() }
    fn txt(e: &Element) -> &TextData { e.text().unwrap() }
    /// A seed whose color offset is 0 (as `Math.random` mocked to 0).
    fn zero_seed() -> f64 { (1..1000).map(|i| i as f64 / 1000.).find(|s| get_color_offset(Some(*s)) == 0).unwrap() }
    fn min_distance(idx: &[usize]) -> usize {
        let d = |a: usize, b: usize| { let x = a.abs_diff(b); x.min(BG_COLORS.len() - x) };
        idx.iter().enumerate().flat_map(|(i, a)| idx[i + 1..].iter().map(move |b| d(*a, *b))).min().unwrap()
    }
    fn palette_index(c: &str) -> usize { BG_COLORS.iter().position(|p| *p == c).unwrap() }
    fn rotated_bounds(e: &Element) -> (f64, f64, f64, f64) {
        let (c, s) = (e.angle.cos().abs(), e.angle.sin().abs());
        let (rw, rh) = (e.width * c + e.height * s, e.width * s + e.height * c);
        let (cx, cy) = (e.x + e.width / 2., e.y + e.height / 2.);
        (cx - rw / 2., cx + rw / 2., cy - rh / 2., cx)
    }

    #[test]
    fn try_parse_number_cases() {
        for (s, v) in [("1", 1.), ("0", 0.), ("-1", -1.), ("0.1", 0.1), (".1", 0.1), ("1.", 1.), ("424.", 424.), ("$1", 1.), ("-.1", -0.1), ("-$1", -1.), ("$-1", -1.)] {
            assert_eq!(try_parse_number(s), Some(v), "{s}");
        }
        for s in ["a", "$", "$a", "-$a"] { assert_eq!(try_parse_number(s), None, "{s}"); }
    }

    #[test]
    fn parses_a_spreadsheet() {
        let r = try_parse_cells(&cells(&[&["time", "value"], &["01:00", "61"], &["02:00", "-60"], &["03:00", "85"], &["04:00", "-67"], &["05:00", "54"], &["06:00", "95"]])).unwrap();
        assert_eq!(r.title.as_deref(), Some("value"));
        assert_eq!(r.labels.unwrap(), ["01:00", "02:00", "03:00", "04:00", "05:00", "06:00"]);
        assert_eq!(r.series, vec![ser("value", &[61., -60., 85., -67., 54., 95.])]);
    }

    #[test]
    fn first_column_labels_when_both_numbers() {
        let r = try_parse_cells(&cells(&[&["time", "value"], &["01", "61"], &["02", "-60"], &["03", "85"], &["04", "-67"], &["05", "54"], &["06", "95"]])).unwrap();
        assert_eq!(r.title.as_deref(), Some("value"));
        assert_eq!(r.labels.unwrap(), ["01", "02", "03", "04", "05", "06"]);
        assert_eq!(r.series, vec![ser("value", &[61., -60., 85., -67., 54., 95.])]);
    }

    #[test]
    fn multi_series_cells() {
        let r = try_parse_cells(&cells(&[&["Metric", "Player A", "Player B", "Player C"], &["Speed", "80", "60", "75"], &["Strength", "65", "85", "70"],
            &["Agility", "90", "70", "88"], &["Intelligence", "70", "88", "92"], &["Stamina", "85", "75", "80"]])).unwrap();
        assert_eq!(r.title.as_deref(), Some("Metric"));
        assert_eq!(r.labels.unwrap(), ["Speed", "Strength", "Agility", "Intelligence", "Stamina"]);
        assert_eq!(r.series, vec![ser("Player A", &[80., 65., 90., 70., 85.]), ser("Player B", &[60., 85., 70., 88., 75.]), ser("Player C", &[75., 70., 88., 92., 80.])]);
    }

    #[test]
    fn header_only_when_all_non_numeric() {
        let r = try_parse_cells(&cells(&[&["Trait", "10", "20"], &["Physical Strength", "4", "8"], &["Strategy", "6", "9"], &["Charisma", "7", "5"]])).unwrap();
        assert_eq!(r.title, None);
        assert_eq!(r.labels.unwrap()[0], "Trait");
        assert_eq!(r.series[0].title.as_deref(), Some("Series 1"));
        assert_eq!(r.series[1].title.as_deref(), Some("Series 2"));
    }

    #[test]
    fn header_without_chart_title() {
        let r = try_parse_cells(&cells(&[&["", "Dunk", "Egg"], &["Physical Strength", "10", "2"], &["Swordsmanship", "8", "1"], &["Political Instinct", "3", "9"]])).unwrap();
        assert_eq!(r.title, None);
        assert_eq!(r.labels.unwrap(), ["Physical Strength", "Swordsmanship", "Political Instinct"]);
        assert_eq!(r.series, vec![ser("Dunk", &[10., 8., 3.]), ser("Egg", &[2., 1., 9.])]);
    }

    #[test]
    fn two_rows_with_and_without_header() {
        let r = try_parse_cells(&cells(&[&["trait", "Dunk", "Egg"], &["Physical Strength", "10", "2"], &["Swordsmanship skill", "8", "1"]])).unwrap();
        assert_eq!(r.title.as_deref(), Some("trait"));
        assert_eq!(r.labels.unwrap(), ["Physical Strength", "Swordsmanship skill"]);
        assert_eq!(r.series, vec![ser("Dunk", &[10., 8.]), ser("Egg", &[2., 1.])]);
        let r = try_parse_cells(&cells(&[&["Physical Strength", "10", "2"], &["Swordsmanship skill", "8", "1"]])).unwrap();
        assert_eq!(r.title, None);
        assert_eq!(r.labels.unwrap(), ["Physical Strength", "Swordsmanship skill"]);
        assert_eq!(r.series, vec![ser("Series 1", &[10., 8.]), ser("Series 2", &[2., 1.])]);
    }

    #[test]
    fn two_columns_need_numbers_in_the_second() {
        assert_eq!(try_parse_cells(&cells(&[&["10", "2"], &["8", "Swordsmanship skill"], &["6", "3"]])), Err("Value is not numeric"));
    }

    #[test]
    fn radar_needs_three_dimensions() {
        let two = sheet("trait", &["Physical Strength", "Swordsmanship skill"], vec![ser("Dunk", &[10., 8.]), ser("Egg", &[2., 1.])]);
        assert!(!is_spreadsheet_valid_for_chart_type(Some(&two), ChartType::Radar));
        assert!(is_spreadsheet_valid_for_chart_type(Some(&two), ChartType::Bar));
        assert!(is_spreadsheet_valid_for_chart_type(Some(&two), ChartType::Line));
        let three = sheet("trait", &["Physical Strength", "Swordsmanship skill", "Political Instinct"], vec![ser("Dunk", &[10., 8., 3.]), ser("Egg", &[2., 1., 9.])]);
        assert!(is_spreadsheet_valid_for_chart_type(Some(&three), ChartType::Radar));
    }

    fn bars(els: &[Element]) -> Vec<&Element> { els.iter().filter(|e| e.ty() == ElementType::Rectangle && e.stroke_width == 1. && e.opacity == 100. && e.roundness.is_none()).collect() }

    /// Axis labels' bottom and the legend labels' top (by original text).
    fn legend_clearance(s: &Spreadsheet, els: &[Element]) -> (usize, usize, f64, f64) {
        let t = texts(els);
        let labels = s.labels.clone().unwrap_or_default();
        let axis: Vec<_> = t.iter().filter(|e| labels.contains(&txt(e).original_text)).collect();
        let legend: Vec<_> = t.iter().filter(|e| s.series.iter().any(|x| x.title.as_deref() == Some(&txt(e).original_text))).collect();
        (axis.len(), legend.len(), axis.iter().map(|e| e.y + e.height).fold(f64::NEG_INFINITY, f64::max), legend.iter().map(|e| e.y).fold(f64::INFINITY, f64::min))
    }

    #[test]
    fn grouped_bars_and_legend() {
        let s = sheet("Trait", &["A", "B", "C", "D", "E"], vec![ser("Dunk", &[10., 8., 3., 2.5, 5.]), ser("Egg", &[2., 1., 9., 8., 9.]), ser("Aerion", &[7., 8., 7., 4., 5.])]);
        let els = render(ChartType::Bar, &s, None);
        assert_eq!(bars(&els).len(), 15);
        let (_, legend, axis_bottom, legend_top) = legend_clearance(&s, &els);
        assert_eq!(legend, 3);
        assert!(legend_top > axis_bottom + 2.);
        // no groups (upstream's charts aren't grouped)
        assert!(els.iter().all(|e| e.group_ids.is_empty()));
    }

    fn four_series() -> Spreadsheet {
        sheet("Trait", &["A", "B", "C", "D", "E"], vec![ser("S1", &[1., 2., 3., 4., 5.]), ser("S2", &[2., 3., 4., 5., 1.]), ser("S3", &[3., 4., 5., 1., 2.]), ser("S4", &[4., 5., 1., 2., 3.])])
    }

    #[test]
    fn bar_series_colors_spread() {
        let els = render(ChartType::Bar, &four_series(), Some(zero_seed()));
        let mut colors: Vec<&str> = vec![];
        for b in bars(&els) { if !colors.contains(&b.background_color.as_str()) { colors.push(&b.background_color); } }
        assert_eq!(colors.len(), 4);
        assert!(min_distance(&colors.iter().map(|c| palette_index(c)).collect::<Vec<_>>()) > 1);
    }

    #[test]
    fn grouped_bars_from_cells_without_header() {
        let s = try_parse_cells(&cells(&[&["Physical Strength", "10", "2", "7"], &["Swordsmanship", "8", "1", "8"], &["Political Instinct", "3", "9", "7"], &["Book Knowledge", "2.5", "8", "4"]])).unwrap();
        let els = render(ChartType::Bar, &s, None);
        assert_eq!(bars(&els).len(), 12);
        let originals: Vec<&str> = texts(&els).iter().map(|e| txt(e).original_text.as_str()).collect();
        for t in ["Series 1", "Series 2", "Series 3"] { assert!(originals.contains(&t)); }
    }

    fn x_axis_width(els: &[Element]) -> f64 {
        els.iter().find(|e| e.is_line() && e.stroke_style == StrokeStyle::Solid && { let p = e.points().unwrap(); p[0][1] == 0. && p[1][1] == 0. && p[1][0] > 0. }).map_or(0., |e| e.width)
    }

    #[test]
    fn multi_series_charts_are_wider() {
        let single = sheet("Trait", &["A", "B", "C", "D"], vec![ser("Trait", &[10., 8., 3., 2.5])]);
        let multi = sheet("Trait", &["A", "B", "C", "D"], vec![ser("Dunk", &[10., 8., 3., 2.5]), ser("Egg", &[2., 1., 9., 8.]), ser("Aerion", &[7., 8., 7., 4.])]);
        for ty in [ChartType::Bar, ChartType::Line] { assert!(x_axis_width(&render(ty, &multi, None)) > x_axis_width(&render(ty, &single, None))); }
    }

    #[test]
    fn bar_labels_wrap_or_ellipsify() {
        let s = sheet("Trait", &["Supercalifragilisticexpialidocious", "Data Flow", "Logic Layer"], vec![ser("Dunk", &[8., 3., 2.5]), ser("Egg", &[1., 9., 8.]), ser("Aerion", &[8., 7., 4.])]);
        let els = render(ChartType::Bar, &s, None);
        let t = texts(&els);
        let long = t.iter().find(|e| e.angle.abs() > 0. && txt(e).text.contains("...")).expect("an ellipsified label");
        assert_eq!(txt(long).original_text, txt(long).text);
        assert!(!txt(long).text.replace("...", "").is_empty());
        let spaced: Vec<_> = t.iter().filter(|e| txt(e).original_text == "Data Flow" || txt(e).original_text == "Logic Layer").collect();
        assert!(spaced.iter().any(|e| txt(e).text.contains('\n')));
        assert!(spaced.iter().all(|e| !txt(e).original_text.is_empty() && !txt(e).original_text.contains('\n')));
    }

    fn check_axis_labels(els: &[Element], n: usize) {
        let axis: Vec<_> = els.iter().filter(|e| e.is_text() && e.angle.abs() > 0.).collect();
        assert_eq!(axis.len(), n);
        let mut b: Vec<_> = axis.iter().map(|e| rotated_bounds(e)).collect();
        for x in &b { assert!(x.2 > 0., "top {}", x.2); }
        b.sort_by(|l, r| l.3.total_cmp(&r.3));
        for w in b.windows(2) { assert!(w[0].1 <= w[1].0 + 2., "{} > {}", w[0].1, w[1].0 + 2.); }
    }

    const LONG_LABELS: [&str; 10] = ["Physical Strength", "Swordsmanship", "Political Instinct", "Book Knowledge", "Strategic Thinking", "charisma", "courage", "Stubbornness", "Empathy", "Practical Survival Skills"];

    #[test]
    fn single_series_bar_labels_below_axis_apart() {
        let s = sheet("Dunk", &LONG_LABELS, vec![ser("Dunk", &[10., 8., 3., 2.5, 5., 7., 9., 8., 8., 9.])]);
        check_axis_labels(&render(ChartType::Bar, &s, None), 10);
    }

    #[test]
    fn multi_series_line_labels_below_axis_apart() {
        let s = sheet("trait", &LONG_LABELS, vec![ser("Dunk", &[10., 8., 3., 2.5, 5., 7., 9., 8., 8., 9.]), ser("Egg", &[2., 1., 9., 8., 9., 8., 7., 9., 8., 4.])]);
        check_axis_labels(&render(ChartType::Line, &s, None), 10);
    }

    #[test]
    fn line_per_series_dot_per_value() {
        let s = sheet("Scores", &["alpha", "beta", "gamma", "delta", "epsilon"], vec![ser("Team A", &[42150., 8300., 95400., 7820., 310500.]), ser("Team B", &[63400., 3150., 51200., 4670., 125800.])]);
        let els = render(ChartType::Line, &s, None);
        assert_eq!(els.iter().filter(|e| e.is_line() && e.stroke_width == 2.).count(), 2);
        assert_eq!(els.iter().filter(|e| e.ty() == ElementType::Ellipse && e.stroke_width == 2.).count(), 10);
        // the maximum, grouped as en-US
        assert!(texts(&els).iter().any(|e| txt(e).text == "310,500"));
    }

    #[test]
    fn line_and_radar_series_colors_spread() {
        let els = render(ChartType::Line, &four_series(), Some(zero_seed()));
        let idx: Vec<usize> = els.iter().filter(|e| e.is_line() && e.stroke_width == 2.).map(|e| palette_index(&e.stroke_color)).collect();
        assert!(min_distance(&idx) > 1);
        let els = render(ChartType::Radar, &four_series(), Some(zero_seed()));
        let idx: Vec<usize> = els.iter().filter(|e| e.is_line_polygon() && e.stroke_width == 2.).map(|e| palette_index(&e.stroke_color)).collect();
        assert_eq!(idx.len(), 4);
        assert!(min_distance(&idx) > 1);
    }

    #[test]
    fn color_seed_is_deterministic() {
        let s = sheet("Trait", &["A", "B", "C", "D"], vec![ser("S1", &[1., 2., 3., 4.]), ser("S2", &[4., 3., 2., 1.]), ser("S3", &[2., 3., 4., 1.])]);
        let colors = |seed: f64| -> Vec<String> { render(ChartType::Line, &s, Some(seed)).iter().filter(|e| e.is_line() && e.stroke_width == 2.).map(|e| e.stroke_color.clone()).collect() };
        assert_eq!(colors(0.125), colors(0.125));
        assert_ne!(colors(0.125), colors(0.875));
    }

    #[test]
    fn line_legend_below_axis_labels() {
        let s = sheet("Scores", &["alpha", "beta", "gamma", "delta", "epsilon"], vec![ser("Team A", &[42150., 8300., 95400., 12600., 310500.]), ser("Team B", &[63400., 3150., 51200., 9200., 125800.])]);
        let (axis, legend, bottom, top) = legend_clearance(&s, &render(ChartType::Line, &s, None));
        assert!(axis > 0);
        assert_eq!(legend, 2);
        assert!(top > bottom + 2.);
    }

    fn polygons(els: &[Element]) -> Vec<&Element> { els.iter().filter(|e| e.is_line_polygon() && e.stroke_width == 2.).collect() }
    fn r(p: [f64; 2]) -> f64 { p[0].hypot(p[1]) }

    #[test]
    fn radar_closed_polygon_per_series() {
        let s = sheet("Metric", &["Speed", "Strength", "Agility", "Intelligence", "Stamina"],
            vec![ser("Player A", &[80., 65., 90., 70., 85.]), ser("Player B", &[60., 85., 70., 88., 75.]), ser("Player C", &[75., 70., 88., 92., 80.])]);
        let els = render(ChartType::Radar, &s, None);
        let p = polygons(&els);
        assert_eq!(p.len(), 3);
        for e in p { let pts = e.points().unwrap(); assert_eq!(pts[0], pts[pts.len() - 1]); }
    }

    #[test]
    fn radar_global_scale_and_log_scale() {
        let labels = ["alpha", "beta", "gamma", "delta", "epsilon"];
        let s = sheet("Scores", &labels, vec![ser("Series 1", &[40000., 8300., 95400., 7820., 5000000.]), ser("Series 2", &[76000., 3150., 51200., 4670., 60000.])]);
        let els = render(ChartType::Radar, &s, None);
        let p = polygons(&els);
        let (a, b) = (p[0].points().unwrap(), p[1].points().unwrap());
        assert!((r(b[0]) / r(a[0]) - 76000. / 40000.).abs() < 0.05);
        assert!(r(a[4]) / r(b[4]) > 50.);
        let s = sheet("Scores", &labels, vec![ser("Scores", &[40000., 8300., 95400., 7820., 5000000.])]);
        let els = render(ChartType::Radar, &s, None);
        let p = polygons(&els)[0].points().unwrap();
        assert!(r(p[0]) > 40.);
        assert!(r(p[4]) > r(p[0]));
        // no 0 / maximum labels
        assert!(!texts(&els).iter().any(|e| txt(e).text == "0" || txt(e).text == "5,000,000"));
    }

    #[test]
    fn radar_wraps_long_axis_labels() {
        let labels = ["Physical Strength", "Swordsmanship", "Political Instinct", "Book Knowledge", "Strategic Thinking", "Charisma", "Courage", "Stubbornness", "Empathy", "Practical Survival Skills"];
        let s = sheet("Trait", &labels, vec![ser("Dunk", &[10., 8., 3., 2.5, 5., 7., 9., 8., 8., 9.]), ser("Egg", &[2., 1., 9., 8., 9., 8., 7., 9., 8., 4.])]);
        let els = render(ChartType::Radar, &s, None);
        let t = texts(&els);
        let wrapped: Vec<_> = t.iter().filter(|e| txt(e).text.contains('\n') && !["Trait", "Dunk", "Egg"].contains(&txt(e).text.as_str())).collect();
        assert!(!wrapped.is_empty());
        assert!(wrapped.iter().all(|e| !txt(e).original_text.contains('\n')));
        assert!(!t.iter().any(|e| txt(e).text.contains("...")));
        assert!(t.iter().any(|e| txt(e).original_text == "Stubbornness" && txt(e).text == "Stubbornness"));
        assert!(t.iter().any(|e| txt(e).original_text == "Physical Strength" && txt(e).text.contains("Physical\nStrength")));
        let top = t.iter().find(|e| txt(e).original_text == "Physical Strength").unwrap();
        let spoke_top = els.iter().filter(|e| e.is_line() && !e.is_line_polygon() && e.stroke_style == StrokeStyle::Solid && e.stroke_width == 1.)
            .map(|e| e.y + e.points().unwrap()[1][1]).fold(f64::INFINITY, f64::min);
        assert!(top.y + top.height < spoke_top - 2.);
        // the title above the axis labels
        let title = t.iter().find(|e| txt(e).font_family == font_family::LILITA_ONE).unwrap();
        let axis_top = t.iter().filter(|e| txt(e).font_family == font_family::EXCALIFONT && txt(e).text != "Dunk" && txt(e).text != "Egg").map(|e| e.y).fold(f64::INFINITY, f64::min);
        assert!(title.y + title.height < axis_top - 4.);
    }

    #[test]
    fn radar_title_and_legend_in_lilita_one() {
        let s = sheet("Trait", &["Physical Strength", "Swordsmanship", "Strategy", "Charisma"], vec![ser("Dunk", &[10., 8., 5., 7.]), ser("Egg", &[2., 1., 9., 8.])]);
        let els = render(ChartType::Radar, &s, None);
        let t = texts(&els);
        let title = t.iter().find(|e| txt(e).text.contains("Trait")).unwrap();
        assert_eq!(txt(title).font_family, font_family::LILITA_ONE);
        assert_eq!(txt(title).original_text, "Trait");
        for n in ["Dunk", "Egg"] { assert_eq!(txt(t.iter().find(|e| txt(e).text == n).unwrap()).font_family, font_family::LILITA_ONE); }
    }

    #[test]
    fn radar_legend_below_lowest_axis_label() {
        let s = sheet("Trait", &["Psychological Warfare", "Divine Favor", "Confidence", "Morale", "Armor Protection long wrapped label from above", "Accuracy", "Agility", "Weapon Reach"],
            vec![ser("David", &[6., 7., 8., 9., 7., 8., 6., 9.]), ser("Goliath", &[9., 3., 2., 6., 10., 2., 8., 1.])]);
        let (axis, legend, bottom, top) = legend_clearance(&s, &render(ChartType::Radar, &s, None));
        assert!(axis > 0 && legend > 0);
        assert!(top > bottom + 2.);
    }

    // tests/charts.test.tsx (`tryParseSpreadsheet`)

    #[test]
    fn spreadsheet_numbers_with_commas() {
        let r = try_parse_spreadsheet("Week Index\tUsers\nWeek 1\t814\nWeek 2\t10,301\nWeek 3\t4,264").unwrap();
        // the snapshot
        assert_eq!(r, Spreadsheet { title: Some("Users".into()), labels: Some(vec!["Week 1".into(), "Week 2".into(), "Week 3".into()]), series: vec![ser("Users", &[814., 10301., 4264.])] });
    }

    #[test]
    fn spreadsheet_delimiters() {
        let r = try_parse_spreadsheet("Metric,Player A,Player B,Player C\nSpeed,80,60,75\nStrength,65,85,70\nAgility,90,70,88\nIntelligence,70,88,92\nStamina,85,75,80").unwrap();
        assert_eq!(r.title.as_deref(), Some("Metric"));
        assert_eq!(r.series[2], ser("Player C", &[75., 70., 88., 92., 80.]));
        let r = try_parse_spreadsheet("\tDunk\tEgg\nPhysical Strength\t10\t2\nSwordsmanship\t8\t1\nPolitical Instinct\t3\t9").unwrap();
        assert_eq!(r, Spreadsheet { title: None, labels: Some(vec!["Physical Strength".into(), "Swordsmanship".into(), "Political Instinct".into()]), series: vec![ser("Dunk", &[10., 8., 3.]), ser("Egg", &[2., 1., 9.])] });
        let r = try_parse_spreadsheet("Physical Strength\t10\t2\nSwordsmanship skill\t8\t1").unwrap();
        assert_eq!(r, Spreadsheet { title: None, labels: Some(vec!["Physical Strength".into(), "Swordsmanship skill".into()]), series: vec![ser("Series 1", &[10., 8.]), ser("Series 2", &[2., 1.])] });
        let r = try_parse_spreadsheet("Metric;Player A;Player B\nSpeed;80;60\nStrength;65;85\nAgility;90;70").unwrap();
        assert_eq!(r, sheet("Metric", &["Speed", "Strength", "Agility"], vec![ser("Player A", &[80., 65., 90.]), ser("Player B", &[60., 85., 70.])]));
        let r = try_parse_spreadsheet("Label\tValue\nA\t10\nB\t20").unwrap();
        assert_eq!(r, sheet("Value", &["A", "B"], vec![ser("Value", &[10., 20.])]));
    }

    #[test]
    fn spreadsheet_wide_data_transposed() {
        let r = try_parse_spreadsheet("trait,Dunk,Egg,Daeron\nPhysical,10,2,7\nMental,10,2,7").unwrap();
        assert_eq!(r, sheet("trait", &["Dunk", "Egg", "Daeron"], vec![ser("Physical", &[10., 2., 7.]), ser("Mental", &[10., 2., 7.])]));
        let r = try_parse_spreadsheet("trait,Dunk,Egg,Daeron\nPhysical,10,2,7").unwrap();
        assert_eq!(r, sheet("Physical", &["Dunk", "Egg", "Daeron"], vec![ser("Physical", &[10., 2., 7.])]));
        let r = try_parse_spreadsheet("Physical,10,2,7").unwrap();
        assert_eq!(r, Spreadsheet { title: Some("Physical".into()), labels: None, series: vec![ser("Physical", &[10., 2., 7.])] });
    }

    #[test]
    fn plain_text_is_not_a_spreadsheet() {
        assert!(try_parse_spreadsheet("hello world").is_err());
        assert!(try_parse_spreadsheet("flowchart LR; A-->B; B-->C{ok?}").is_err());
        assert_eq!(to_locale_string(2.5), "2.5");
        assert_eq!(to_locale_string(1234567.891), "1,234,567.891");
    }
}
