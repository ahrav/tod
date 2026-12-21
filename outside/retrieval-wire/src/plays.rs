use crate::cases::make_with;
use crate::consumer::{BindEnd, Config, Consumer, Entry, FindEnd, ReadEnd, Store};
use crate::ruled::Ruled;
use crate::scenes::Player;
use crate::step::{Need, Verdict};
use crate::wire::{Key, Source, Tick};
use crate::world::Link;

pub trait Plays: Sized {
    fn start(config: Config, player: Player, store: Store) -> Self;

    fn carried(&self) -> Store;

    fn bind(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        sources: &[Source],
        session: Option<&'static str>,
    ) -> BindEnd;

    fn find(
        &mut self,
        link: &mut dyn Link,
        query: &'static str,
        sources: &[Source],
        limit: usize,
        wait: Tick,
    ) -> FindEnd;

    fn read(&mut self, link: &mut dyn Link, source: Source, key: Key, wait: Tick) -> ReadEnd;

    fn gather(&mut self, link: &mut dyn Link, need: &Need) -> Verdict;

    fn record(&self) -> &[Entry];

    fn kept_keys(&self) -> Vec<(Source, Key)>;

    fn bound(&self) -> bool;
}

macro_rules! plays {
    ($name:ident, $start:expr, $carried:expr) => {
        impl Plays for $name {
            fn start(config: Config, player: Player, store: Store) -> Self {
                $start(config, player, store)
            }

            fn carried(&self) -> Store {
                $carried(self)
            }

            fn bind(
                &mut self,
                link: &mut dyn Link,
                principal: &'static str,
                sources: &[Source],
                session: Option<&'static str>,
            ) -> BindEnd {
                $name::bind(self, link, principal, sources, session)
            }

            fn find(
                &mut self,
                link: &mut dyn Link,
                query: &'static str,
                sources: &[Source],
                limit: usize,
                wait: Tick,
            ) -> FindEnd {
                $name::find(self, link, query, sources, limit, wait)
            }

            fn read(
                &mut self,
                link: &mut dyn Link,
                source: Source,
                key: Key,
                wait: Tick,
            ) -> ReadEnd {
                $name::read(self, link, source, key, wait)
            }

            fn gather(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
                $name::gather(self, link, need)
            }

            fn record(&self) -> &[Entry] {
                &self.record
            }

            fn kept_keys(&self) -> Vec<(Source, Key)> {
                $name::kept_keys(self)
            }

            fn bound(&self) -> bool {
                self.binding().is_some()
            }
        }
    };
}

fn flagged(config: Config, player: Player, store: Store) -> Consumer {
    make_with(config, player.flaw, player.picks, store)
}

fn by_rule(config: Config, _: Player, _: Store) -> Ruled {
    Ruled::new(config, crate::host::current().start())
}

plays!(Consumer, flagged, Consumer::store);
plays!(Ruled, by_rule, |_: &Ruled| Store::default());
