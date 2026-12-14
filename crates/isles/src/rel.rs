//! Small helpers for building and reading Relvar tuples.

use std::collections::BTreeMap;

use relvar::{Relation, RelationType, ScalarType, ScalarValue, Tuple, TupleType};

use crate::error::{AlgebraExt, GameError, Result};

/// A typed attribute value, for building tuples.
pub type Field<'a> = (&'a str, ScalarValue);

/// An `Int` field.
#[must_use]
pub const fn int(name: &str, value: i64) -> Field<'_> {
    (name, ScalarValue::Int(value))
}

/// A `String` field.
#[must_use]
pub fn text<'a>(name: &'a str, value: &str) -> Field<'a> {
    (name, ScalarValue::String(value.to_string()))
}

/// A `Bool` field.
#[must_use]
pub const fn boolean(name: &str, value: bool) -> Field<'_> {
    (name, ScalarValue::Bool(value))
}

/// The heading of a tuple with these fields.
fn heading_of(fields: &[Field<'_>]) -> TupleType {
    fields.iter().fold(TupleType::new(), |ty, (name, value)| {
        ty.with_attribute(*name, value.scalar_type())
    })
}

/// A tuple with these fields.
///
/// # Errors
///
/// [`GameError::Algebra`] if a name repeats.
pub fn row(fields: &[Field<'_>]) -> Result<Tuple> {
    let heading = heading_of(fields);
    let values: BTreeMap<String, ScalarValue> = fields
        .iter()
        .map(|(name, value)| ((*name).to_string(), value.clone()))
        .collect();
    Tuple::from_map(heading, values).alg()
}

/// A relation type from `(attribute, type)` pairs.
#[must_use]
pub fn relation_type(attrs: &[(&str, ScalarType)]) -> RelationType {
    RelationType::new(attrs.iter().fold(TupleType::new(), |ty, (name, t)| {
        ty.with_attribute(*name, t.clone())
    }))
}

/// A relation of `ty` holding `tuples`.
///
/// # Errors
///
/// [`GameError::Algebra`] if a tuple does not have the heading.
pub fn relation(ty: RelationType, tuples: impl IntoIterator<Item = Tuple>) -> Result<Relation> {
    Relation::from_tuples(ty, tuples).alg()
}

/// Reads an `Int` attribute.
///
/// # Errors
///
/// [`GameError::Corrupt`] if the attribute is missing or not an `Int`.
pub fn get_int(t: &Tuple, attr: &str) -> Result<i64> {
    t.get_typed::<i64>(attr)
        .ok_or_else(|| GameError::Corrupt(format!("attribute {attr} is not an Int")))
}

/// The `String` value of an attribute, if it has one.
#[must_use]
pub fn text_of<'t>(t: &'t Tuple, attr: &str) -> Option<&'t str> {
    match t.get(attr)? {
        ScalarValue::String(s) => Some(s.as_str()),
        _ => None,
    }
}

/// Reads a `String` attribute.
///
/// # Errors
///
/// [`GameError::Corrupt`] if the attribute is missing or not a `String`.
pub fn get_text<'t>(t: &'t Tuple, attr: &str) -> Result<&'t str> {
    crate::rel::text_of(t, attr)
        .ok_or_else(|| GameError::Corrupt(format!("attribute {attr} is not a String")))
}

/// Reads a `Bool` attribute.
///
/// # Errors
///
/// [`GameError::Corrupt`] if the attribute is missing or not a `Bool`.
pub fn get_bool(t: &Tuple, attr: &str) -> Result<bool> {
    t.get_typed::<bool>(attr)
        .ok_or_else(|| GameError::Corrupt(format!("attribute {attr} is not a Bool")))
}

/// Reads a non-negative count stored as an `Int`.
///
/// # Errors
///
/// [`GameError::Corrupt`] if the attribute is missing, not an `Int` or negative.
pub fn get_count(t: &Tuple, attr: &str) -> Result<u32> {
    let n = get_int(t, attr)?;
    u32::try_from(n).map_err(|_| GameError::Corrupt(format!("{attr} = {n} is not a count")))
}

/// The `Int` values of one attribute across a relation.
///
/// # Errors
///
/// [`GameError::Corrupt`] if a tuple lacks the attribute.
pub fn ints(rel: &Relation, attr: &str) -> Result<Vec<i64>> {
    let mut out: Vec<i64> = rel
        .tuples()
        .map(|t| get_int(t, attr))
        .collect::<Result<_>>()?;
    out.sort_unstable();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_round_trips() {
        let t = row(&[int("a", 3), text("b", "x"), boolean("c", true)]).unwrap();
        assert_eq!(get_int(&t, "a").unwrap(), 3);
        assert_eq!(get_text(&t, "b").unwrap(), "x");
        assert!(get_bool(&t, "c").unwrap());
        assert_eq!(get_count(&t, "a").unwrap(), 3);
        assert!(get_int(&t, "b").is_err());
        assert!(get_text(&t, "z").is_err());
        assert!(get_bool(&t, "a").is_err());
    }

    #[test]
    fn negative_count_is_corrupt() {
        let t = row(&[int("n", -1)]).unwrap();
        assert!(matches!(get_count(&t, "n"), Err(GameError::Corrupt(_))));
    }

    #[test]
    fn row_heading_matches_relation_type() {
        let ty = relation_type(&[("a", ScalarType::Int), ("b", ScalarType::String)]);
        let rel = relation(ty, [row(&[int("a", 1), text("b", "x")]).unwrap()]).unwrap();
        assert_eq!(rel.cardinality(), 1);
        assert_eq!(ints(&rel, "a").unwrap(), vec![1]);
    }
}
