//! The signature X's embed widget adds to its look-ups. Since 2026-12-18 X
//! answers 403 without it. The parameters are made up from the post ID alone:
//! there is no key, login or cookie in them. Worked out by the react-tweet
//! project (MIT, vercel/react-tweet#229); X can change it at any time.

use super::token::to_radix36;

/// The page the widget runs on, which X expects in the `Origin` header.
pub(super) const EMBED_ORIGIN: &str = "https://platform.twitter.com";

/// The extra query parameters, in the order the widget sends them.
pub(super) fn signature(post_id: &str) -> Vec<(String, String)> {
    let id = post_id.parse::<f64>().unwrap_or(0.0);
    let mut numbers = Numbers::from_id(post_id);
    let mut parameters = Vec::new();
    // The widget draws its limit again on every pass, so this must too.
    while (parameters.len() as f64) < numbers.between(4.0, 10.0) {
        let name = to_radix36(numbers.next()).chars().skip(2).take(6).collect();
        let product = javascript_number(id * numbers.byte());
        let keep = numbers.between(7.0, 15.0) as usize;
        let tail = &product[product.len().saturating_sub(keep)..];
        let digits = tail.split('e').next().unwrap_or_default();
        let reversed: String = digits.chars().rev().filter(|c| *c != '0').collect();
        let value = reversed.parse::<f64>().unwrap_or(0.0) * std::f64::consts::PI;
        parameters.push((name, to_radix36(value).replacen('.', "8", 1)));
    }
    parameters
}

/// JavaScript's `String(value)` for a whole, non-negative number.
fn javascript_number(value: f64) -> String {
    if value < 1e21 {
        value.to_string()
    } else {
        format!("{value:e}").replace('e', "e+")
    }
}

/// The widget's random numbers, which start from the post ID and so are the
/// same every time: the "mulberry32" generator, in 32-bit arithmetic.
struct Numbers(i32);

impl Numbers {
    fn from_id(post_id: &str) -> Self {
        let seed = post_id.bytes().fold(9_i32, |seed, byte| {
            (seed ^ i32::from(byte)).wrapping_mul(387_420_489)
        });
        Self(seed ^ shifted(seed, 9))
    }

    /// From 0 up to, but not including, 1.
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut mixed = self.0;
        mixed = (mixed ^ shifted(mixed, 15)).wrapping_mul(mixed | 1);
        mixed ^= mixed.wrapping_add((mixed ^ shifted(mixed, 7)).wrapping_mul(mixed | 61));
        f64::from((mixed ^ shifted(mixed, 14)) as u32) / 4_294_967_296.0
    }

    fn byte(&mut self) -> f64 {
        (self.next() * 256.0).floor()
    }

    /// From `low` to `high`, to two decimals.
    fn between(&mut self, low: f64, high: f64) -> f64 {
        let value = self.byte() * (high - low) / 255.0 + low;
        (value * 100.0).round() / 100.0
    }
}

/// JavaScript's `value >>> by`.
fn shifted(value: i32, by: u32) -> i32 {
    ((value as u32) >> by) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values were produced by JavaScript (V8) on 2026-12-22, when
    /// 190,913 random IDs gave the same answer in both.
    #[test]
    fn matches_the_widget() {
        let query = |id: &str| -> String {
            let pairs: Vec<String> = signature(id)
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            pairs.join("&")
        };
        assert_eq!(
            query("20"),
            "ze8mfk=k88uky2gg23&j1ghe1=l489jzjbkh2l&pyx60j=68a70akmheav&cs3zr6=p84s16ahxl7f&fakayn=21k8d1xsh8oz&04bfdv=268jflo5t1gs&vntql1=2f8yq440qrk8"
        );
        assert_eq!(
            query("1546621080298835970"),
            "gu8gfg=ije8wf72s7z&fjsq67=1hu8d20lqo32&7iiwqp=12v27a68ef7p&7510al=b684gisnyxfb&r4qigz=373r8dvotvph&8el0ix=l8z878r91c49&0ccu3o=3hvnhr8gnpag&f3k5i1=2976tlxz86e4"
        );
        // Long enough that JavaScript writes the products as "4.7e+21".
        assert_eq!(
            query("18446744073709551615"),
            "vazdz3=1c98atr7eomc&gn12mp=cz8z88y15x3f&4j6ywt=udr5zn8s97eh&lepv6z=mj7t84fk4ema&ckx6nr=105fy8tvz7fee&sslk9w=1168bgqk10xm&sn6o39=bua8ohfcbfcv&xhofvm=ngx1r3898vjd"
        );
    }
}
