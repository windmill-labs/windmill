//! Parameters for tokio-postgres's `*_typed` methods on connections to a user's database.
//!
//! `query`, `query_one`, `query_opt` and `execute` given a SQL string prepare a named statement
//! in one round trip and run it in the next. A transaction-mode pooler (PgBouncer, Supavisor) may
//! hand those to different server connections, which then fail with `prepared statement "sN"
//! does not exist`. The `*_typed` methods parse, bind and run an unnamed statement in a single
//! round trip, but need each parameter's type up front: [`typed`] takes it from the Rust type, as
//! tokio-postgres only checks the pairing at run time.
//!
//! A result column of a type the client has not seen yet (an enum, a domain, an extension type)
//! is looked up while the rows are already streaming, so on a large result the lookup waits
//! behind unread rows: cast such columns (`::text`) in these queries.

use tokio_postgres::types::{ToSql, Type};

pub trait PgParamType {
    fn pg_type() -> Type;
}

macro_rules! pg_param_type {
    ($($rust:ty => $pg:ident),* $(,)?) => {
        $(impl PgParamType for $rust {
            fn pg_type() -> Type {
                Type::$pg
            }
        })*
    };
}

pg_param_type!(
    str => TEXT,
    String => TEXT,
    bool => BOOL,
    i16 => INT2,
    i32 => INT4,
    i64 => INT8,
    u32 => OID,
    f64 => FLOAT8,
    [String] => TEXT_ARRAY,
    [&str] => TEXT_ARRAY,
    Vec<String> => TEXT_ARRAY,
    Vec<&str> => TEXT_ARRAY,
    Vec<&String> => TEXT_ARRAY,
    Vec<Option<String>> => TEXT_ARRAY,
    Vec<i64> => INT8_ARRAY,
    Vec<u32> => OID_ARRAY,
);

impl<T: PgParamType + ?Sized> PgParamType for &T {
    fn pg_type() -> Type {
        T::pg_type()
    }
}

impl<T: PgParamType> PgParamType for Option<T> {
    fn pg_type() -> Type {
        T::pg_type()
    }
}

/// A parameter for a `*_typed` method, typed after its Rust type.
pub fn typed<T: PgParamType + ToSql + Sync>(value: &T) -> (&(dyn ToSql + Sync), Type) {
    (value, T::pg_type())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mapping_is_accepted_by_its_to_sql() {
        fn check<T: PgParamType + ToSql + Sync>(_: &T) {
            assert!(T::accepts(&T::pg_type()), "{}", std::any::type_name::<T>());
        }
        check(&"a");
        check(&String::new());
        check(&true);
        check(&0i16);
        check(&0i32);
        check(&0i64);
        check(&0u32);
        check(&0f64);
        check(&vec![String::new()]);
        check(&vec!["a"]);
        check(&vec![&String::new()]);
        check(&vec![Some(String::new())]);
        check(&vec![0i64]);
        check(&vec![0u32]);
        check(&&[String::new()][..]);
        check(&&["a"][..]);
        check(&Some(String::new()));
        check(&None::<i64>);
    }
}
