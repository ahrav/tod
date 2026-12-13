mod recovery {
    use tod::recovery::{ITEMS, PAGE, drain_after_stop};
    use tod_core::ports::wiring::InMemoryPorts;

    #[test]
    fn successor_drains_the_backlog() {
        let family = InMemoryPorts::new(0);
        let drained = drain_after_stop(
            &|| family.worker().ports(),
            &|millis| family.record_store().advance(millis),
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        let drained = drained.expect("the driver's checks hold");
        assert_eq!(drained.items, ITEMS);
        assert_eq!(drained.claims, ITEMS);
        assert_eq!(drained.contexts, ITEMS);
        assert_eq!(drained.steps, ITEMS);
        assert_eq!(drained.polls, ITEMS.div_ceil(PAGE as u64));
        assert!(
            tod::drained_line(&drained).is_some(),
            "a drain that passes the checks gives a line"
        );
    }
}
