//! Decimal formatting for finite formula values. Callers bound digits to 0..=100.

pub(super) fn fixed(x: f64, digits: usize) -> String {
    if x.abs() >= 1e21 {
        return format!("{x:e}").replace('e', "e+");
    }
    let x = if x == 0.0 { 0.0 } else { x };
    let mut out = format!("{x:.digits$}");
    // Rust uses ties-to-even. For fixed decimals a tie instead increases
    // the magnitude. Detect exact halfway values without rounding x*10^d.
    // The omitted factor 5^d is 1 mod 4, so it preserves both a half
    // fraction and the parity of the digit immediately before it.
    let binary = x.abs() * 2.0_f64.powi(digits as i32);
    if binary % 2.0 == 0.5 {
        // A tie rounded down ends in an even digit, so no carry is possible.
        let even = out.pop().expect("fixed decimal has a final digit");
        out.push(char::from(even as u8 + 1));
    }
    out
}

pub(super) fn round(x: f64, digits: usize) -> f64 {
    if x.fract() == 0.0 {
        return x;
    }
    let scale = 10.0_f64.powi(digits as i32);
    let scaled = x * scale;
    if scaled.abs() >= 9_007_199_254_740_992.0 {
        return x;
    }
    // A numeric half rounds toward positive infinity, even below zero.
    let rounded = if scaled.fract() == -0.5 {
        scaled.ceil()
    } else {
        scaled.round()
    };
    rounded / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_half_is_distinct_from_a_nearby_binary_value() {
        assert_eq!(fixed(2.5, 0), "3");
        assert_eq!(fixed(-2.5, 0), "-3");
        assert_eq!(fixed(1.25, 1), "1.3");
        assert_eq!(fixed(-1.75, 1), "-1.8");
        assert_eq!(fixed(1.125, 2), "1.13");
        assert_eq!(fixed(2.55, 1), "2.5");
        assert_eq!(fixed(-0.0, 2), "0.00");
        assert_eq!(fixed(1e21, 4), "1e+21");
        assert_eq!(fixed(1.0, 100).len(), 102);
        assert_eq!(round(-2.5, 0), -2.0);
        assert_eq!(round(-1.25, 1), -1.2);
        assert_eq!(round(f64::MAX, 100), f64::MAX);
    }
}
