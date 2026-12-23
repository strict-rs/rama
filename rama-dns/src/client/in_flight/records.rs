//! Each native record family shares a typed table, allocated on first use.
use super::{Abandoned, Arc, InFlight, OnceLock, Outcome};
use crate::{
    client::resolver::ServiceBindingRecord,
    wire::{Name, Txt},
};
use rama_net::address::Ipv6AddrWithOptZone;
use std::net::Ipv4Addr;

/// Select the table with this record's concrete result type.
pub(crate) trait Record: Sized {
    fn flights<K>(tables: &RecordFlights<K>) -> &InFlight<K, Outcome<Self>>;
}

#[derive(Debug, Clone)]
pub(crate) struct RecordFlights<K> {
    tables: Arc<Tables<K>>,
    abandoned: Abandoned,
}

impl<K> Default for RecordFlights<K> {
    fn default() -> Self {
        Self::new(Abandoned::Finish)
    }
}

impl<K> RecordFlights<K> {
    pub(crate) fn new(abandoned: Abandoned) -> Self {
        Self {
            tables: Arc::new(Tables::new()),
            abandoned,
        }
    }

    #[cfg(test)]
    pub(crate) fn shares_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.tables, &other.tables)
    }

    #[cfg(test)]
    pub(crate) fn abandoned(&self) -> Abandoned {
        self.abandoned
    }
}

macro_rules! record_families {
    ($($field:ident: $record:ty),+ $(,)?) => {
        #[derive(Debug)]
        struct Tables<K> {
            $($field: OnceLock<InFlight<K, Outcome<$record>>>,)+
        }

        impl<K> Tables<K> {
            fn new() -> Self {
                Self { $($field: OnceLock::new(),)+ }
            }
        }

        #[cfg(all(test, any(windows, target_vendor = "apple")))]
        impl<K> RecordFlights<K> {
            pub(crate) fn running(&self) -> usize {
                [$(self.tables.$field.get().map_or(0, InFlight::running)),+].into_iter().sum()
            }
        }

        $(impl Record for $record {
            fn flights<K>(tables: &RecordFlights<K>) -> &InFlight<K, Outcome<Self>> {
                tables.tables.$field.get_or_init(|| InFlight::new(tables.abandoned))
            }
        })+
    };
}

record_families!(
    a: Ipv4Addr,
    aaaa: Ipv6AddrWithOptZone,
    cname: Name,
    txt: Txt,
    binding: ServiceBindingRecord,
);
