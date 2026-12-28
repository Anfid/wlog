const ARABIC_DECIMAL_SEPARATOR: &str = "٫";

/// Number format and field delimiter spreadsheets on this system expect in CSV
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberFormat {
    pub decimal: String,
    /// Other digits directly follow it in Unicode
    pub zero_digit: char,
    /// Field delimiter. A single byte, as that's all CSV writers and spreadsheets support
    pub list: u8,
}

impl NumberFormat {
    /// Each platform is asked the way its native spreadsheet app asks, so pasted or imported
    /// CSV parses there: macOS and Windows ignore `LANG`/`LC_*` and use the regional settings
    pub fn system() -> Self {
        Self::new(
            platform::decimal_separator(),
            platform::zero_digit(),
            platform::list_separator(),
        )
    }

    /// Without a usable list separator follows the Excel convention: a comma, unless it's
    /// already taken by decimals. Excel also does that when both are configured to be the same
    fn new(decimal: Option<String>, zero_digit: Option<char>, list: Option<String>) -> Self {
        let decimal = decimal
            .filter(|separator| !separator.is_empty())
            .unwrap_or_else(|| ".".to_owned());
        // ASCII digits are the safest choice with any other separator, even if the locale has
        // its own ones, but mixed with the Arabic separator they don't form a valid number
        let zero_digit = zero_digit
            .filter(|_| decimal == ARABIC_DECIMAL_SEPARATOR)
            .unwrap_or('0');
        let list = list
            .filter(|separator| *separator != decimal)
            .and_then(|separator| match separator.as_bytes() {
                [byte] => Some(*byte),
                _ => None,
            })
            .unwrap_or(if decimal == "," { b';' } else { b',' });
        Self {
            decimal,
            zero_digit,
            list,
        }
    }

    /// Converts a plain `1.5`-like number
    pub fn localize(&self, number: &str) -> String {
        number
            .chars()
            .map(|c| match c.to_digit(10) {
                Some(digit) => char::from_u32(self.zero_digit as u32 + digit)
                    .unwrap_or(c)
                    .to_string(),
                None if c == '.' => self.decimal.clone(),
                None => c.to_string(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_separator_resolution() {
        let data = [
            (None, None, ".", b','),
            (Some(""), Some(""), ".", b','),
            (Some("."), None, ".", b','),
            (Some(","), None, ",", b';'),
            (Some("."), Some(";"), ".", b';'),
            (Some(","), Some("|"), ",", b'|'),
            (Some(","), Some(","), ",", b';'),
            (Some("."), Some("; "), ".", b','),
        ];
        for (decimal, list, expected_decimal, expected_list) in data {
            assert_eq!(
                NumberFormat::new(decimal.map(str::to_owned), None, list.map(str::to_owned)),
                NumberFormat {
                    decimal: expected_decimal.to_owned(),
                    zero_digit: '0',
                    list: expected_list,
                },
                "{decimal:?} {list:?}"
            );
        }
    }

    #[test]
    fn number_localization() {
        let data = [
            (".", '0', "17.25"),
            (",", '0', "17,25"),
            ("٫", '٠', "١٧٫٢٥"),
            ("٫", '۰', "۱۷٫۲۵"),
            // Bengali has its own digits, but a common separator
            (".", '০', "17.25"),
        ];
        for (decimal, zero_digit, expected) in data {
            let format = NumberFormat::new(Some(decimal.to_owned()), Some(zero_digit), None);
            assert_eq!(format.localize("17.25"), expected);
        }
    }
}

/// Same lookup as Numbers: System Settings region, including a custom number format
#[cfg(target_os = "macos")]
mod platform {
    use objc2_foundation::{NSLocale, NSNumber, NSNumberFormatter};

    pub fn decimal_separator() -> Option<String> {
        Some(NSLocale::currentLocale().decimalSeparator().to_string())
    }

    pub fn zero_digit() -> Option<char> {
        NSNumberFormatter::new()
            .stringFromNumber(&NSNumber::new_i32(0))?
            .to_string()
            .chars()
            .find(|c| c.is_numeric())
    }

    /// macOS has no such setting
    pub fn list_separator() -> Option<String> {
        None
    }
}

/// Same values as Excel reads: the user's regional settings, including custom separators.
/// Env vars are ignored, as Git Bash and MSYS set `LANG=en_US.UTF-8` regardless of the region
#[cfg(windows)]
mod platform {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    pub fn decimal_separator() -> Option<String> {
        regional_setting("sDecimal")
    }

    /// Native digits only affect how Windows displays numbers, not the regional format
    pub fn zero_digit() -> Option<char> {
        None
    }

    pub fn list_separator() -> Option<String> {
        regional_setting("sList")
    }

    fn regional_setting(name: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Control Panel\International")
            .and_then(|key| key.get_value(name))
            .ok()
    }
}

/// No system-wide region setting outside of the environment, so it's resolved from
/// `LC_ALL`, `LC_NUMERIC` and `LANG` like any POSIX tool; `LC_NUMERIC=C` forces a dot
#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::posix;
    use icu_decimal::DecimalFormatter;
    use icu_decimal::input::Decimal;
    use icu_locale_core::Locale;

    pub fn decimal_separator() -> Option<String> {
        posix::separator_in(&formatted_half()?).map(str::to_owned)
    }

    pub fn zero_digit() -> Option<char> {
        formatted_half()?.chars().find(|c| c.is_numeric())
    }

    /// Formatting a sample keeps us on ICU's public API instead of its symbol data
    fn formatted_half() -> Option<String> {
        posix::locale(|var| std::env::var(var).ok())
            .as_deref()
            .and_then(posix::bcp47_name)
            .and_then(|name| name.parse::<Locale>().ok())
            .and_then(|locale| DecimalFormatter::try_new(locale.into(), Default::default()).ok())
            .map(|formatter| {
                let mut half = Decimal::from(5);
                half.multiply_pow10(-1);
                formatter.format(&half).to_string()
            })
    }

    /// POSIX locales don't define one
    pub fn list_separator() -> Option<String> {
        None
    }
}

/// Free of platform APIs, so it's tested on every platform and not only where it's used
#[cfg(any(test, not(any(target_os = "macos", windows))))]
mod posix {
    /// POSIX treats an empty variable as unset
    pub fn locale(var: impl Fn(&str) -> Option<String>) -> Option<String> {
        ["LC_ALL", "LC_NUMERIC", "LANG"]
            .into_iter()
            .filter_map(var)
            .find(|value| !value.is_empty())
    }

    /// `es_ES.UTF-8` → `es-ES`; `C` and `POSIX` have no BCP 47 equivalent
    pub fn bcp47_name(posix_locale: &str) -> Option<String> {
        posix_locale
            .split(['.', '@'])
            .next()
            .filter(|name| !name.is_empty() && !matches!(*name, "C" | "POSIX"))
            .map(|name| name.replace('_', "-"))
    }

    /// Digits are stripped by property since some locales don't use ASCII ones
    pub fn separator_in(formatted_number: &str) -> Option<&str> {
        Some(formatted_number.trim_matches(char::is_numeric))
            .filter(|separator| !separator.is_empty())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<String> + 'a {
            |name| {
                vars.iter()
                    .find(|(var, _)| *var == name)
                    .map(|(_, value)| value.to_string())
            }
        }

        #[test]
        fn locale_precedence() {
            let all = [("LC_ALL", "a"), ("LC_NUMERIC", "n"), ("LANG", "l")];
            assert_eq!(locale(env(&all)).as_deref(), Some("a"));
            assert_eq!(locale(env(&all[1..])).as_deref(), Some("n"));
            assert_eq!(locale(env(&all[2..])).as_deref(), Some("l"));
            assert_eq!(
                locale(env(&[("LC_ALL", ""), ("LANG", "l")])).as_deref(),
                Some("l")
            );
            assert_eq!(locale(env(&[])), None);
        }

        #[test]
        fn posix_to_bcp47() {
            let data = [
                ("es_ES.UTF-8", Some("es-ES")),
                ("de_DE@euro", Some("de-DE")),
                ("sr_RS.UTF-8@latin", Some("sr-RS")),
                ("ru", Some("ru")),
                ("C", None),
                ("C.UTF-8", None),
                ("POSIX", None),
                (".UTF-8", None),
            ];
            for (posix, expected) in data {
                assert_eq!(bcp47_name(posix).as_deref(), expected, "{posix}");
            }
        }

        #[test]
        fn separator_extraction() {
            assert_eq!(separator_in("1.5"), Some("."));
            assert_eq!(separator_in("1,5"), Some(","));
            assert_eq!(separator_in("١٫٥"), Some("٫"));
            assert_eq!(separator_in("15"), None);
        }
    }
}
