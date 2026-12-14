//! Placing a process in the group of an application rule list.

use crate::PlaceRefusal;

enum_mapping!(PlaceRefusal <=> PlaceRefusal {
    NotSupported <=> NotSupported,
    NoRule <=> NoRule,
    UnknownCaller <=> UnknownCaller,
});
