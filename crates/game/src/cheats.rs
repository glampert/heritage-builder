use common::hash::{self, PreHashedKeyMap, StringHash};
use proc_macros::DrawDebugUi;

// ----------------------------------------------
// CheatsLookup
// ----------------------------------------------

type CheatsLookupMap = PreHashedKeyMap<StringHash, (&'static str, &'static mut bool)>;

pub trait CheatsLookup {
    fn lookup(&self) -> &CheatsLookupMap;
    fn lookup_mut(&mut self) -> &mut CheatsLookupMap;

    fn find_by_name(&self, cheat_name: &str) -> Option<bool> {
        self.find_by_hash(hash::fnv1a_from_str(cheat_name))
    }

    fn find_by_hash(&self, cheat_hash: StringHash) -> Option<bool> {
        self.lookup().get(&cheat_hash).map(|(_, cheat)| **cheat)
    }

    fn try_set_by_name(&mut self, cheat_name: &str, value: bool) -> Result<(), &'static str> {
        self.try_set_by_hash(hash::fnv1a_from_str(cheat_name), value)
    }

    fn try_set_by_hash(&mut self, cheat_hash: StringHash, value: bool) -> Result<(), &'static str> {
        self.lookup_mut().get_mut(&cheat_hash).map(|(_, cheat)| **cheat = value).ok_or("Game cheat not found!")
    }
}

macro_rules! game_cheats {
    (
        $($cheat_name:ident = $default_val:literal),* $(,)?
    ) => {
        #[derive(DrawDebugUi)]
        pub struct Cheats {
            #[debug_ui(skip)]
            lookup: CheatsLookupMap,
            $(
                #[debug_ui(edit)]
                pub $cheat_name: bool,
            )*
        }

        impl Cheats {
            const fn new() -> Self {
                Self {
                    lookup: hash::new_const_hash_map(),
                    $(
                        $cheat_name: $default_val,
                    )*
                }
            }

            fn insert(lookup: &mut CheatsLookupMap, name: &'static str, cheat: &'static mut bool) {
                let _ = lookup.insert(hash::fnv1a_from_str(name), (name, cheat))
                    .is_none_or(|(name, _)| panic!("Game cheat '{name}' registered twice!"));
            }

            fn build_lookup(&'static mut self) {
                $(
                    Self::insert(&mut self.lookup, stringify!($cheat_name), &mut self.$cheat_name);
                )*
            }
        }

        // Every cheat's value, to put back later (Cheats::restore).
        #[derive(Copy, Clone, PartialEq, Eq, Debug)]
        pub struct CheatValues {
            $(
                pub $cheat_name: bool,
            )*
        }

        impl Cheats {
            pub fn snapshot(&self) -> CheatValues {
                CheatValues {
                    $(
                        $cheat_name: self.$cheat_name,
                    )*
                }
            }

            pub fn restore(&mut self, values: &CheatValues) {
                $(
                    self.$cheat_name = values.$cheat_name;
                )*
            }
        }

        impl CheatsLookup for Cheats {
            #[inline] fn lookup(&self) -> &CheatsLookupMap { &self.lookup }
            #[inline] fn lookup_mut(&mut self) -> &mut CheatsLookupMap { &mut self.lookup }
        }
    }
}

// ----------------------------------------------
// Game Cheats
// ----------------------------------------------

game_cheats! {
    ignore_worker_requirements = false,
    ignore_tile_cost = false,
    // Placed buildings are finished at once instead of starting as construction sites.
    instant_construction = false,
    // The developer editor places construction sites, as the player does, instead of finished buildings.
    build_sites_in_editor = false,
    // Monuments are placed finished, every stage built, in any game: the game's offer and its site
    // don't hold, though each is still placed once a game (docs/plans/monuments.md).
    instant_monuments = false,
    // Fire and collapse risks don't build up (docs/plans/city-risks.md); the test harness turns it on.
    no_city_risks = false,
    // Workers stay where they are: the labour allocation doesn't run (crate::labour); the test
    // harness turns it on, so tests staff buildings by hand.
    freeze_labour = false,
    // Every tile can be built in a campaign mission, the ones it doesn't unlock too
    // (docs/plans/missions-1-5.md, §2).
    unlock_all = false,
    // Every save fails (GameSession::save_game), to see what the player is told.
    fail_saves = false,
    // Every load of a save fails (GameSession::load_save_game), to see what the player is told.
    fail_loads = false,
}

// ----------------------------------------------
// Global Instance
// ----------------------------------------------

common::singleton! { CHEATS_SINGLETON, Cheats }

pub fn initialize() {
    Cheats::get_mut().build_lookup();
}

pub fn get() -> &'static Cheats {
    Cheats::get()
}

pub fn get_mut() -> &'static mut Cheats {
    Cheats::get_mut()
}
