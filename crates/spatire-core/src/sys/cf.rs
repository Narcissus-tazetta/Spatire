use objc2_core_foundation::{
    CFArray, CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use serde_json::{Map, Number, Value};

/// Converts a property-list-like CF object into JSON so private API results can be inspected and
/// deserialized with serde instead of walking CF types by hand.
pub fn to_json(obj: &CFType) -> Value {
    if let Some(s) = obj.downcast_ref::<CFString>() {
        return Value::String(s.to_string());
    }
    if let Some(b) = obj.downcast_ref::<CFBoolean>() {
        return Value::Bool(b.as_bool());
    }
    if let Some(n) = obj.downcast_ref::<CFNumber>() {
        if n.is_float_type() {
            return n
                .as_f64()
                .and_then(Number::from_f64)
                .map_or(Value::Null, Value::Number);
        }
        return n.as_i64().map_or(Value::Null, |v| Value::Number(v.into()));
    }
    if let Some(a) = obj.downcast_ref::<CFArray>() {
        // SAFETY: CFArray elements are always CF objects.
        let a: &CFArray<CFType> = unsafe { a.cast_unchecked() };
        return Value::Array(a.iter().map(|v| to_json(&v)).collect());
    }
    if let Some(d) = obj.downcast_ref::<CFDictionary>() {
        // SAFETY: CFDictionary keys and values are always CF objects.
        let d: &CFDictionary<CFType, CFType> = unsafe { d.cast_unchecked() };
        let (keys, values) = d.to_vecs();
        let mut map = Map::new();
        for (k, v) in keys.iter().zip(values.iter()) {
            let key = match to_json(k) {
                Value::String(s) => s,
                other => other.to_string(),
            };
            map.insert(key, to_json(v));
        }
        return Value::Object(map);
    }
    if let Some(data) = obj.downcast_ref::<CFData>() {
        return Value::String(data.to_vec().iter().map(|b| format!("{b:02x}")).collect());
    }
    Value::String(format!(
        "<CFType {}>",
        objc2_core_foundation::CFGetTypeID(Some(obj))
    ))
}

pub fn number_array(values: &[i64]) -> CFRetained<CFArray<CFNumber>> {
    let numbers: Vec<CFRetained<CFNumber>> = values.iter().map(|v| CFNumber::new_i64(*v)).collect();
    CFArray::from_retained_objects(&numbers)
}
