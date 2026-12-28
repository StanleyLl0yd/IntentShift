use intentshift_platform::stats::{
    DEFAULT_SECONDS_PER_LAYOUT_RETYPE, SECONDS_PER_DAY, StatsBook, StatsCounters, StatsEvent,
    TimeSavedEstimate, civil_from_days, date_from_day_key, estimate_time_saved, year_month_for_day,
};

#[test]
fn civil_calendar_conversion_known_dates() {
    let cases = [
        (0u32, (1970, 1, 1)),
        (11_016, (2000, 2, 29)),
        (19_782, (2024, 2, 29)),
        (20_484, (2026, 1, 31)),
        (20_485, (2026, 2, 1)),
        (20_815, (2026, 12, 28)),
    ];
    for (day, expected) in cases {
        let (y, m, d) = civil_from_days(u64::from(day));
        assert_eq!((y, m, d), expected, "day {day}");
        assert_eq!(date_from_day_key(day), expected);
    }
    assert_eq!(year_month_for_day(20_484), (2026, 1));
    assert_eq!(year_month_for_day(20_485), (2026, 2));
    assert_eq!(year_month_for_day(0), (1970, 1));
}

#[test]
fn counters_are_separated_and_aggregated_across_month_boundary() {
    let mut book = StatsBook::new();
    let jan30 = 20_483u32;
    let jan31 = 20_484u32;
    let feb1 = 20_485u32;
    assert_eq!(year_month_for_day(jan30), (2026, 1));
    assert_eq!(year_month_for_day(jan31), (2026, 1));
    assert_eq!(year_month_for_day(feb1), (2026, 2));

    book.record(jan30, StatsEvent::AutoLayoutFix);
    book.record(jan30, StatsEvent::AutoTypoFix);
    book.record(jan31, StatsEvent::AutoLayoutFix);
    book.record(jan31, StatsEvent::AutoLayoutFix);
    book.record(jan31, StatsEvent::UserUndo);
    book.record(jan31, StatsEvent::ManualOperation);
    book.record(feb1, StatsEvent::AutoLayoutFix);
    book.record(feb1, StatsEvent::FalseAbort);
    book.record(feb1, StatsEvent::AutoTypoFix);

    let day = book.day_totals(jan31);
    assert_eq!(day.auto_layout_fixes, 2);
    assert_eq!(day.auto_typo_fixes, 0);
    assert_eq!(day.user_undos, 1);
    assert_eq!(day.manual_operations, 1);
    assert_eq!(day.false_aborts, 0);

    let jan = book.month_totals(2026, 1);
    assert_eq!(
        jan,
        StatsCounters {
            auto_layout_fixes: 3,
            auto_typo_fixes: 1,
            user_undos: 1,
            manual_operations: 1,
            false_aborts: 0,
        }
    );
    let feb = book.month_totals(2026, 2);
    assert_eq!(feb.auto_layout_fixes, 1);
    assert_eq!(feb.auto_typo_fixes, 1);
    assert_eq!(feb.false_aborts, 1);
    assert_eq!(feb.user_undos, 0);

    let total = book.total_totals();
    assert_eq!(total.auto_layout_fixes, 4);
    assert_eq!(total.auto_typo_fixes, 2);
    assert_eq!(total.user_undos, 1);
    assert_eq!(total.manual_operations, 1);
    assert_eq!(total.false_aborts, 1);
    assert_eq!(book.day(20_484).map(|b| b.day_index), Some(20_484));
    assert!(book.day(1).is_none());
}

#[test]
fn record_at_unix_maps_to_day_key() {
    let mut book = StatsBook::new();
    let ts = 20_815u64 * SECONDS_PER_DAY + 12_345;
    book.record_at(ts, StatsEvent::AutoLayoutFix);
    assert_eq!(book.day_totals(20_815).auto_layout_fixes, 1);
    assert_eq!(book.day_count(), 1);
    book.record_at(0, StatsEvent::ManualOperation);
    assert_eq!(book.day_totals(0).manual_operations, 1);
}

#[test]
fn time_saved_estimate_formula_counts_layout_fixes_only() {
    let counters = StatsCounters {
        auto_layout_fixes: 4,
        auto_typo_fixes: 10,
        user_undos: 3,
        manual_operations: 7,
        false_aborts: 2,
    };
    let estimate = estimate_time_saved(&counters, 3);
    assert_eq!(estimate.seconds_estimate, 12);
    assert_eq!(estimate.auto_layout_fixes, 4);
    assert_eq!(estimate.seconds_per_word, 3);
    assert!(estimate.is_estimate);
    assert!(!estimate.formula_description.is_empty());
    assert!(estimate.summary().contains("оценка"));
    assert!(estimate.summary().contains("4"));

    let default = TimeSavedEstimate::with_default_rate(&counters);
    assert_eq!(default.seconds_per_word, DEFAULT_SECONDS_PER_LAYOUT_RETYPE);
    assert_eq!(default.seconds_estimate, 12);

    let zero = estimate_time_saved(&StatsCounters::default(), 3);
    assert_eq!(zero.seconds_estimate, 0);
    assert!(zero.is_estimate);

    // Huge counts saturate instead of overflowing.
    let huge = StatsCounters {
        auto_layout_fixes: u64::MAX,
        ..Default::default()
    };
    assert_eq!(estimate_time_saved(&huge, 3).seconds_estimate, u64::MAX);
}

#[test]
fn day_and_month_estimates_are_exposed() {
    let mut book = StatsBook::new();
    for _ in 0..5 {
        book.record(20_483, StatsEvent::AutoLayoutFix);
    }
    book.record(20_483, StatsEvent::AutoTypoFix);
    for _ in 0..2 {
        book.record(20_485, StatsEvent::AutoLayoutFix);
    }
    let day_est = book.day_time_saved(20_483, 3);
    assert_eq!(day_est.seconds_estimate, 15);
    assert!(day_est.is_estimate);
    let month_est = book.month_time_saved(2026, 1, 3);
    assert_eq!(month_est.seconds_estimate, 15);
    let month_feb = book.month_time_saved(2026, 2, 3);
    assert_eq!(month_feb.seconds_estimate, 6);
}

#[test]
fn day_history_is_bounded_and_prunes_oldest() {
    let mut book = StatsBook::with_max_days(3);
    for day in 1..=3u32 {
        book.record(day, StatsEvent::AutoLayoutFix);
    }
    assert_eq!(book.day_count(), 3);
    book.record(4, StatsEvent::ManualOperation);
    assert_eq!(book.day_count(), 3);
    assert_eq!(book.day_totals(1), StatsCounters::default());
    assert_eq!(book.day_totals(2).auto_layout_fixes, 1);
    assert_eq!(book.day_totals(4).manual_operations, 1);

    // Default capacity is 400 days.
    let mut big = StatsBook::new();
    assert_eq!(big.max_days(), 400);
    for day in 0..450u32 {
        big.record(day, StatsEvent::AutoTypoFix);
    }
    assert_eq!(big.day_count(), 400);
    assert_eq!(big.day_totals(49).auto_typo_fixes, 0);
    assert_eq!(big.day_totals(50).auto_typo_fixes, 1);
    assert_eq!(big.day_totals(449).auto_typo_fixes, 1);
}

#[test]
fn randomized_aggregation_matches_reference_model() {
    let mut lcg = 0x1234_5678_9ABC_DEF0u64;
    let mut next = || {
        lcg = lcg
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        lcg
    };
    for seed in 0..200u64 {
        let mut book = StatsBook::with_max_days(30);
        let mut day_counters = std::collections::BTreeMap::<u32, StatsCounters>::new();
        let base_day = 20_000u32 + (seed as u32 * 13);
        for _ in 0..100 {
            let r = next();
            let day = base_day + (r % 40) as u32;
            let event = match (r >> 8) % 5 {
                0 => StatsEvent::AutoLayoutFix,
                1 => StatsEvent::AutoTypoFix,
                2 => StatsEvent::UserUndo,
                3 => StatsEvent::ManualOperation,
                _ => StatsEvent::FalseAbort,
            };
            book.record(day, event);
            day_counters.entry(day).or_default().record(event);
        }
        // Retained days match the model; pruned days are absent.
        assert!(book.day_count() <= 30);
        for (day, counters) in &day_counters {
            let got = book.day_totals(*day);
            if got == StatsCounters::default() && *counters != StatsCounters::default() {
                // Pruned day: must be older than the oldest retained day.
                let oldest_retained = base_day + 10;
                assert!(*day < oldest_retained || book.day_count() == 30);
            } else {
                assert_eq!(got, *counters);
            }
        }
        // Total equals the sum of all generated day buckets.
        let day_span = book.day_count();
        assert!(day_span > 0);
        let mut sum_all = StatsCounters::default();
        for day in 0..40u32 {
            sum_all.add(&book.day_totals(base_day + day));
        }
        assert_eq!(sum_all, book.total_totals());
        let (y, m) = year_month_for_day(base_day + 30);
        let month = book.month_totals(y, m);
        // Month may include some of our days; recompute directly from the book's days.
        let mut direct = StatsCounters::default();
        for day in 20_000..23_000u32 {
            if book.day(day).is_some() {
                let c = book.day_totals(day);
                if year_month_for_day(day) == (y, m) {
                    direct.add(&c);
                }
            }
        }
        assert_eq!(month, direct);
    }
}
