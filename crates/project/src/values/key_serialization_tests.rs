use super::*;

#[test]
fn semantic_keys_serialize_their_borrowed_text_without_cloning() {
    fn check<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(key: T) {
        let mut output = [0_u8; 64];
        let mut cursor = std::io::Cursor::new(output.as_mut_slice());
        let measured = allocation_counter::measure(|| {
            serde_json::to_writer(&mut cursor, &key).unwrap();
        });
        assert_eq!(measured.count_total, 0);
        let length = usize::try_from(cursor.position()).unwrap();
        assert_eq!(&output[..length], b"\"_Kept_Case09\"");
        assert_eq!(serde_json::from_slice::<T>(&output[..length]).unwrap(), key);
        assert!(serde_json::from_str::<T>("\"bad port\"").is_err());
    }
    check(PortKey::try_from("_Kept_Case09".to_owned()).unwrap());
    check(ParameterKey::try_from("_Kept_Case09".to_owned()).unwrap());
}
