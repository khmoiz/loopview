//! Lenient typed fields for transcript lines. Each field reads like the `serde_json::Value` accessors
//! (`as_str`, `as_u64`, `as_i64`, `as_bool`, `get` on an object, `as_array`): a value of another type is
//! `None`, never an error. Fields a struct does not name are skipped without allocation.
use std::borrow::Cow;
use std::marker::PhantomData;

use serde::de::{value::MapAccessDeserializer, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// A field value of kind `T`, or None when it is missing or of another JSON type.
pub(crate) struct Lax<T>(pub Option<T>);

impl<T> Default for Lax<T> {
    fn default() -> Self {
        Lax(None)
    }
}

/// A JSON object read into `T` (`Value::get` on a non-object gives nothing).
pub(crate) struct Obj<T>(pub T);

impl<T> Lax<Obj<T>> {
    pub(crate) fn get(&self) -> Option<&T> {
        self.0.as_ref().map(|o| &o.0)
    }
}

impl<'a> Lax<Cow<'a, str>> {
    pub(crate) fn str(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

/// How each JSON type maps to `Self`. The default for each is "not this kind".
pub(crate) trait Kind<'de>: Sized {
    fn str(_: Cow<'de, str>) -> Option<Self> {
        None
    }
    fn u64(_: u64) -> Option<Self> {
        None
    }
    fn i64(_: i64) -> Option<Self> {
        None
    }
    fn bool(_: bool) -> Option<Self> {
        None
    }
    fn map<A: MapAccess<'de>>(mut m: A) -> Result<Option<Self>, A::Error> {
        while m.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn seq<A: SeqAccess<'de>>(mut s: A) -> Result<Option<Self>, A::Error> {
        while s.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }
}

impl<'de: 'a, 'a> Kind<'de> for Cow<'a, str> {
    fn str(s: Cow<'de, str>) -> Option<Self> {
        Some(s)
    }
}

impl Kind<'_> for u64 {
    fn u64(n: u64) -> Option<Self> {
        Some(n)
    }
}

impl Kind<'_> for i64 {
    fn u64(n: u64) -> Option<Self> {
        i64::try_from(n).ok()
    }
    fn i64(n: i64) -> Option<Self> {
        Some(n)
    }
}

impl Kind<'_> for bool {
    fn bool(b: bool) -> Option<Self> {
        Some(b)
    }
}

impl<'de, T: Deserialize<'de>> Kind<'de> for Obj<T> {
    fn map<A: MapAccess<'de>>(m: A) -> Result<Option<Self>, A::Error> {
        T::deserialize(MapAccessDeserializer::new(m)).map(|t| Some(Obj(t)))
    }
}

impl<'de, T: Deserialize<'de>> Kind<'de> for Vec<T> {
    fn seq<A: SeqAccess<'de>>(mut s: A) -> Result<Option<Self>, A::Error> {
        let mut v = Vec::new();
        while let Some(x) = s.next_element()? {
            v.push(x);
        }
        Ok(Some(v))
    }
}

struct V<T>(PhantomData<T>);

impl<'de, T: Kind<'de>> Visitor<'de> for V<T> {
    type Value = Lax<T>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_borrowed_str<E>(self, s: &'de str) -> Result<Lax<T>, E> {
        Ok(Lax(T::str(Cow::Borrowed(s))))
    }
    fn visit_str<E>(self, s: &str) -> Result<Lax<T>, E> {
        Ok(Lax(T::str(Cow::Owned(s.to_owned()))))
    }
    fn visit_string<E>(self, s: String) -> Result<Lax<T>, E> {
        Ok(Lax(T::str(Cow::Owned(s))))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Lax<T>, E> {
        Ok(Lax(T::u64(n)))
    }
    fn visit_i64<E>(self, n: i64) -> Result<Lax<T>, E> {
        Ok(Lax(T::i64(n)))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Lax<T>, E> {
        Ok(Lax(None))
    }
    fn visit_bool<E>(self, b: bool) -> Result<Lax<T>, E> {
        Ok(Lax(T::bool(b)))
    }
    fn visit_unit<E>(self) -> Result<Lax<T>, E> {
        Ok(Lax(None))
    }
    fn visit_none<E>(self) -> Result<Lax<T>, E> {
        Ok(Lax(None))
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Lax<T>, D::Error> {
        Lax::deserialize(d)
    }
    fn visit_map<A: MapAccess<'de>>(self, m: A) -> Result<Lax<T>, A::Error> {
        T::map(m).map(Lax)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, s: A) -> Result<Lax<T>, A::Error> {
        T::seq(s).map(Lax)
    }
}

impl<'de, T: Kind<'de>> Deserialize<'de> for Lax<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(V(PhantomData))
    }
}
