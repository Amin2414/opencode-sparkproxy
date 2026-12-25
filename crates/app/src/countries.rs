//! SparkProxy location list, in the exact order of the app's dropdown
//! (index 0 is "Random", countries start at index 1).

#[derive(Clone, Copy, Debug)]
pub struct Country {
    pub index: usize,
    pub name: &'static str,
    pub code: &'static str,
}

impl Country {
    pub fn is_virtual(&self) -> bool {
        self.name.contains("(virtual)")
    }
    /// Key format used in SparkProxy's settings.json: `XX\0`.
    pub fn key(&self) -> String {
        format!("{}\0", self.code)
    }
}

pub const COUNTRIES: &[Country] = &[
    Country { index: 1, name: "Afghanistan (virtual)", code: "AF" },
    Country { index: 2, name: "Albania", code: "AL" },
    Country { index: 3, name: "Algeria (virtual)", code: "DZ" },
    Country { index: 4, name: "Andorra (virtual)", code: "AD" },
    Country { index: 5, name: "Angola (virtual)", code: "AO" },
    Country { index: 6, name: "Argentina", code: "AR" },
    Country { index: 7, name: "Armenia", code: "AM" },
    Country { index: 8, name: "Aruba (virtual)", code: "AW" },
    Country { index: 9, name: "Australia", code: "AU" },
    Country { index: 10, name: "Austria", code: "AT" },
    Country { index: 11, name: "Azerbaijan", code: "AZ" },
    Country { index: 12, name: "Bahamas (virtual)", code: "BS" },
    Country { index: 13, name: "Bahrain", code: "BH" },
    Country { index: 14, name: "Bangladesh", code: "BD" },
    Country { index: 15, name: "Barbados (virtual)", code: "BB" },
    Country { index: 16, name: "Belarus", code: "BY" },
    Country { index: 17, name: "Belgium", code: "BE" },
    Country { index: 18, name: "Bermuda (virtual)", code: "BM" },
    Country { index: 19, name: "Bolivia (virtual)", code: "BO" },
    Country { index: 20, name: "Bosnia and Herzegovina", code: "BA" },
    Country { index: 21, name: "Brazil", code: "BR" },
    Country { index: 22, name: "British Virgin Islands (virtual)", code: "VG" },
    Country { index: 23, name: "Brunei (virtual)", code: "BN" },
    Country { index: 24, name: "Bulgaria", code: "BG" },
    Country { index: 25, name: "Cambodia", code: "KH" },
    Country { index: 26, name: "Cameroon (virtual)", code: "CM" },
    Country { index: 27, name: "Canada", code: "CA" },
    Country { index: 28, name: "Cayman Islands (virtual)", code: "KY" },
    Country { index: 29, name: "Chad (virtual)", code: "TD" },
    Country { index: 30, name: "Chile", code: "CL" },
    Country { index: 31, name: "China", code: "CN" },
    Country { index: 32, name: "Colombia", code: "CO" },
    Country { index: 33, name: "Comoros (virtual)", code: "KM" },
    Country { index: 34, name: "Costa Rica", code: "CR" },
    Country { index: 35, name: "Cote d'Ivoire (virtual)", code: "CI" },
    Country { index: 36, name: "Croatia", code: "HR" },
    Country { index: 37, name: "Cuba (virtual)", code: "CU" },
    Country { index: 38, name: "Cyprus", code: "CY" },
    Country { index: 39, name: "Czech Republic", code: "CZ" },
    Country { index: 40, name: "Denmark", code: "DK" },
    Country { index: 41, name: "Ecuador", code: "EC" },
    Country { index: 42, name: "Egypt", code: "EG" },
    Country { index: 43, name: "El Salvador", code: "SV" },
    Country { index: 44, name: "Estonia", code: "EE" },
    Country { index: 45, name: "Finland", code: "FI" },
    Country { index: 46, name: "France", code: "FR" },
    Country { index: 47, name: "Gabon (virtual)", code: "GA" },
    Country { index: 48, name: "Georgia", code: "GE" },
    Country { index: 49, name: "Germany", code: "DE" },
    Country { index: 50, name: "Greece", code: "GR" },
    Country { index: 51, name: "Guatemala", code: "GT" },
    Country { index: 52, name: "Guinea (virtual)", code: "GN" },
    Country { index: 53, name: "Honduras", code: "HN" },
    Country { index: 54, name: "Hong Kong", code: "HK" },
    Country { index: 55, name: "Hungary", code: "HU" },
    Country { index: 56, name: "Iceland", code: "IS" },
    Country { index: 57, name: "India", code: "IN" },
    Country { index: 58, name: "Indonesia", code: "ID" },
    Country { index: 59, name: "Iraq", code: "IQ" },
    Country { index: 60, name: "Ireland", code: "IE" },
    Country { index: 61, name: "Isle of Man", code: "IM" },
    Country { index: 62, name: "Israel", code: "IL" },
    Country { index: 63, name: "Italy", code: "IT" },
    Country { index: 64, name: "Japan", code: "JP" },
    Country { index: 65, name: "Jordan (virtual)", code: "JO" },
    Country { index: 66, name: "Kazakhstan", code: "KZ" },
    Country { index: 67, name: "Kenya (virtual)", code: "KE" },
    Country { index: 68, name: "Kuwait (virtual)", code: "KW" },
    Country { index: 69, name: "Laos", code: "LA" },
    Country { index: 70, name: "Latvia", code: "LV" },
    Country { index: 71, name: "Lebanon", code: "LB" },
    Country { index: 72, name: "Lithuania", code: "LT" },
    Country { index: 73, name: "Luxembourg", code: "LU" },
    Country { index: 74, name: "Malaysia", code: "MY" },
    Country { index: 75, name: "Malta", code: "MT" },
    Country { index: 76, name: "Mauritius (virtual)", code: "MU" },
    Country { index: 77, name: "Mexico", code: "MX" },
    Country { index: 78, name: "Moldova", code: "MD" },
    Country { index: 79, name: "Monaco (virtual)", code: "MC" },
    Country { index: 80, name: "Morocco", code: "MA" },
    Country { index: 81, name: "Myanmar (virtual)", code: "MM" },
    Country { index: 82, name: "Nepal", code: "NP" },
    Country { index: 83, name: "Netherlands", code: "NL" },
    Country { index: 84, name: "New Zealand", code: "NZ" },
    Country { index: 85, name: "Nicaragua", code: "NI" },
    Country { index: 86, name: "Nigeria", code: "NG" },
    Country { index: 87, name: "Norway", code: "NO" },
    Country { index: 88, name: "Oman", code: "OM" },
    Country { index: 89, name: "Pakistan", code: "PK" },
    Country { index: 90, name: "Palestine (virtual)", code: "PS" },
    Country { index: 91, name: "Panama", code: "PA" },
    Country { index: 92, name: "Paraguay", code: "PY" },
    Country { index: 93, name: "Peru", code: "PE" },
    Country { index: 94, name: "Philippines", code: "PH" },
    Country { index: 95, name: "Poland", code: "PL" },
    Country { index: 96, name: "Portugal", code: "PT" },
    Country { index: 97, name: "Puerto Rico", code: "PR" },
    Country { index: 98, name: "Qatar", code: "QA" },
    Country { index: 99, name: "Romania", code: "RO" },
    Country { index: 100, name: "Russia", code: "RU" },
    Country { index: 101, name: "Rwanda (virtual)", code: "RW" },
    Country { index: 102, name: "Saudi Arabia", code: "SA" },
    Country { index: 103, name: "Senegal (virtual)", code: "SN" },
    Country { index: 104, name: "Serbia", code: "RS" },
    Country { index: 105, name: "Singapore", code: "SG" },
    Country { index: 106, name: "Slovakia", code: "SK" },
    Country { index: 107, name: "Slovenia", code: "SI" },
    Country { index: 108, name: "Somalia (virtual)", code: "SO" },
    Country { index: 109, name: "South Africa", code: "ZA" },
    Country { index: 110, name: "South Korea", code: "KR" },
    Country { index: 111, name: "Spain", code: "ES" },
    Country { index: 112, name: "Sweden", code: "SE" },
    Country { index: 113, name: "Switzerland", code: "CH" },
    Country { index: 114, name: "Taiwan", code: "TW" },
    Country { index: 115, name: "Tajikistan (virtual)", code: "TJ" },
    Country { index: 116, name: "Tanzania (virtual)", code: "TZ" },
    Country { index: 117, name: "Thailand", code: "TH" },
    Country { index: 118, name: "Turkey", code: "TR" },
    Country { index: 119, name: "Uganda (virtual)", code: "UG" },
    Country { index: 120, name: "Ukraine", code: "UA" },
    Country { index: 121, name: "United Arab Emirates", code: "AE" },
    Country { index: 122, name: "United Kingdom", code: "GB" },
    Country { index: 123, name: "United States", code: "US" },
    Country { index: 124, name: "Uruguay", code: "UY" },
    Country { index: 125, name: "Vietnam", code: "VN" },
];

pub fn by_code(code: &str) -> Option<&'static Country> {
    COUNTRIES.iter().find(|c| c.code.eq_ignore_ascii_case(code))
}

pub fn name_of(code: &str) -> &'static str {
    by_code(code).map(|c| c.name).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_complete_and_ordered() {
        assert_eq!(COUNTRIES.len(), 125);
        for (i, c) in COUNTRIES.iter().enumerate() {
            assert_eq!(c.index, i + 1);
            assert_eq!(c.code.len(), 2);
        }
        let mut codes: Vec<&str> = COUNTRIES.iter().map(|c| c.code).collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), 125);
        assert_eq!(COUNTRIES[0].code, "AF");
        assert_eq!(COUNTRIES[124].code, "VN");
        assert_eq!(by_code("CN").unwrap().index, 31);
        assert_eq!(by_code("cn").unwrap().code, "CN");
        assert!(by_code("AF").unwrap().is_virtual());
        assert!(!by_code("AL").unwrap().is_virtual());
    }
}
