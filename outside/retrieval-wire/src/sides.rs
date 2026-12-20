#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rebind {
    #[default]
    Replaces,
    Keeps,
    Refuses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sides {
    pub bare_binding: bool,
    pub binding_id_by_session: bool,
    pub bare_gap: bool,
    pub reports_lacks_alone: bool,
    pub serves_newer: bool,
    pub hidden_reads_denied: bool,
    pub reads_lag: bool,
    pub stale_among_gaps: bool,
    pub stale_without_freshness: bool,
    pub ended_as_denied: bool,
    pub unnamed_replies: bool,
    pub term: Option<crate::wire::Tick>,
    pub rebind: Rebind,
}

pub const CHOICES: [(u8, &str); 8] = [
    (1, "how a Bind reply is paired with its Bind"),
    (10, "over what a request id is unique"),
    (14, "what a gap is"),
    (15, "a source asked and left out of the reply"),
    (24, "content under another revision than the expected one"),
    (27, "what `denied` speaks of at Read"),
    (30, "whether a Read can be stale"),
    (35, "whether stale data is a gap"),
];

impl Sides {
    pub const FIRST: Sides = Sides {
        bare_binding: false,
        binding_id_by_session: false,
        bare_gap: false,
        reports_lacks_alone: false,
        serves_newer: false,
        hidden_reads_denied: false,
        reads_lag: false,
        stale_among_gaps: false,
        stale_without_freshness: false,
        ended_as_denied: false,
        unnamed_replies: false,
        term: None,
        rebind: Rebind::Replaces,
    };

    pub const OTHER: Sides = Sides {
        bare_binding: true,
        binding_id_by_session: true,
        bare_gap: true,
        reports_lacks_alone: true,
        serves_newer: true,
        hidden_reads_denied: true,
        reads_lag: true,
        stale_among_gaps: true,
        stale_without_freshness: false,
        ended_as_denied: false,
        unnamed_replies: false,
        term: None,
        rebind: Rebind::Replaces,
    };

    pub fn only(choice: u8) -> Sides {
        let mut sides = Sides::FIRST;
        match choice {
            1 => sides.bare_binding = true,
            10 => sides.binding_id_by_session = true,
            14 => sides.bare_gap = true,
            15 => sides.reports_lacks_alone = true,
            24 => sides.serves_newer = true,
            27 => sides.hidden_reads_denied = true,
            30 => sides.reads_lag = true,
            35 => sides.stale_among_gaps = true,
            _ => {}
        }
        sides
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Picks {
    pub takes_bare_binding: bool,
    pub ids_from_store: bool,
    pub bare_gap_is_denial: bool,
    pub unreported_is_whole: bool,
    pub denied_key_is_gone: bool,
    pub finds_after_denied: bool,
    pub confirms_by_find: bool,
    pub every_gap_lacks: bool,
    pub rebinds: bool,
    pub ids_from_both: bool,
    pub own_reads_local: bool,
    pub ids_minted: bool,
    pub clock_stands_still: bool,
    pub draw_repeats: bool,
    pub ids_ported: bool,
    pub pairs_by_binding: bool,
    pub takes_unnamed: bool,
    pub ends_by_clock: bool,
    pub rebinds_ahead: bool,
    pub ends_as_ruled: bool,
    pub new_id_in_binding: bool,
    pub binds_each_step: bool,
    pub one_try: bool,
}

impl Picks {
    pub const NONE: Picks = Picks {
        takes_bare_binding: false,
        ids_from_store: false,
        bare_gap_is_denial: false,
        unreported_is_whole: false,
        denied_key_is_gone: false,
        finds_after_denied: false,
        confirms_by_find: false,
        every_gap_lacks: false,
        rebinds: false,
        ids_from_both: false,
        own_reads_local: false,
        ids_minted: false,
        clock_stands_still: false,
        draw_repeats: false,
        ids_ported: false,
        pairs_by_binding: false,
        takes_unnamed: false,
        ends_by_clock: false,
        rebinds_ahead: false,
        ends_as_ruled: false,
        new_id_in_binding: false,
        binds_each_step: false,
        one_try: false,
    };

    pub const RULED: Picks = Picks {
        ids_from_store: true,
        every_gap_lacks: true,
        ..Picks::NONE
    };

    pub const ENDS: Picks = Picks {
        rebinds: true,
        ..Picks::RULED
    };

    pub const PORTED: Picks = Picks {
        every_gap_lacks: true,
        rebinds: true,
        ids_ported: true,
        pairs_by_binding: true,
        ends_as_ruled: true,
        ..Picks::NONE
    };

    pub const BY_ID_ALONE: Picks = Picks {
        pairs_by_binding: false,
        ..Picks::PORTED
    };

    pub const WIDE: Picks = Picks {
        takes_bare_binding: true,
        ids_from_store: true,
        bare_gap_is_denial: false,
        unreported_is_whole: false,
        denied_key_is_gone: false,
        finds_after_denied: true,
        confirms_by_find: true,
        every_gap_lacks: true,
        rebinds: false,
        ids_from_both: false,
        own_reads_local: false,
        ids_minted: false,
        clock_stands_still: false,
        draw_repeats: false,
        ids_ported: false,
        pairs_by_binding: false,
        takes_unnamed: false,
        ends_by_clock: false,
        rebinds_ahead: false,
        ends_as_ruled: false,
        new_id_in_binding: false,
        binds_each_step: false,
        one_try: false,
    };
}
