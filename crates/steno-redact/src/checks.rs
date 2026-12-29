//! The check digits of numbers. A number with the right one is almost never something else.
//!
//! A check gets the letters and digits of a number as values: 0 to 9, and 10 to 35 for A to Z. The formats in
//! `countries` already made sure of how many there are. There's no clock here, so a date of birth can be in the future.

pub type Check = fn(&[u32]) -> bool;

/// The values of the letters and digits in a text.
pub fn values(text: &str) -> Vec<u32> {
    text.chars().filter_map(|character| character.to_digit(36)).collect()
}

/// Sums each value times its weight, starting over with the weights when there are more values.
fn weighted(values: &[u32], weights: &[u32]) -> u32 {
    values.iter().zip(weights.iter().cycle()).map(|(value, weight)| value * weight).sum()
}

/// The digit that makes a sum divisible by 11, or 0 when that would take two digits.
fn mod_11(values: &[u32], weights: &[u32]) -> u32 {
    (11 - weighted(values, weights) % 11) % 11 % 10
}

fn number(digits: &[u32]) -> u64 {
    digits.iter().fold(0, |number, &digit| number * 10 + u64::from(digit))
}

/// The number that the two digits from `at` make.
fn two(digits: &[u32], at: usize) -> u32 {
    digits[at] * 10 + digits[at + 1]
}

fn is_day(month: u32, day: u32) -> bool {
    let days = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (1..=12).contains(&month) && (1..=days[month as usize - 1]).contains(&day)
}

/// For formats that nothing else has.
pub fn any(_: &[u32]) -> bool {
    true
}

pub fn luhn(d: &[u32]) -> bool {
    let double = |digit: &u32| if *digit > 4 { digit * 2 - 9 } else { digit * 2 };
    let sum: u32 = d.iter().rev().enumerate().map(|(at, digit)| if at % 2 == 1 { double(digit) } else { *digit }).sum();
    sum.is_multiple_of(10)
}

/// What's left after dividing by 97, with two digits for each letter, as IBANs use.
pub fn mod_97(values: impl IntoIterator<Item = u32>) -> u32 {
    values.into_iter().fold(0, |rest, value| (rest * if value > 9 { 100 } else { 10 } + value) % 97)
}

/// ISO 7064 with 11 and 10.
pub fn iso_11_10(d: &[u32]) -> bool {
    d.iter().fold(5, |sum, digit| (if sum == 0 { 10 } else { sum } * 2 % 11 + digit) % 10) == 1
}

/// The check digit of bar codes.
pub fn ean(d: &[u32]) -> bool {
    weighted(d, &[1, 3]).is_multiple_of(10)
}

pub fn nl_person(d: &[u32]) -> bool {
    match weighted(d, &[9, 8, 7, 6, 5, 4, 3, 2, 10]) % 11 {
        0 => true,
        // The education number.
        5 => d.starts_with(&[1, 0]),
        _ => false,
    }
}

pub fn nl_account(d: &[u32]) -> bool {
    weighted(d, &[9, 8, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(11)
}

pub fn be_person(d: &[u32]) -> bool {
    let (front, check) = (number(&d[..9]), number(&d[9..]));
    // The month is 20 or 40 higher for foreigners, and there's a 2 in front for who was born from 2000 on.
    two(d, 2) % 20 <= 12
        && two(d, 4) <= 31
        && [front, 2_000_000_000 + front].iter().any(|front| 97 - front % 97 == check)
}

pub fn be_account(d: &[u32]) -> bool {
    let rest = number(&d[..10]) % 97;
    (if rest == 0 { 97 } else { rest }) == number(&d[10..])
}

pub fn de_tax(d: &[u32]) -> bool {
    // Of the first ten digits, exactly one is there two or three times.
    let counts = (0..10).map(|digit| d[..10].iter().filter(|&&other| other == digit).count());
    let more: Vec<_> = counts.filter(|&count| count > 1).collect();
    d[0] != 0 && matches!(more[..], [2 | 3]) && iso_11_10(d)
}

pub fn de_pension(d: &[u32]) -> bool {
    let letter = d[8] - 9;
    let digits = [&d[..8], &[letter / 10, letter % 10], &d[9..11]].concat();
    let weights = [2, 1, 2, 5, 7, 1, 2, 1, 2, 1, 2, 1];
    let sum: u32 = digits.iter().zip(weights).map(|(digit, weight)| digit * weight / 10 + digit * weight % 10).sum();
    (1..=12).contains(&two(d, 4)) && sum % 10 == d[11]
}

pub fn at_person(d: &[u32]) -> bool {
    d[0] != 0 && weighted(d, &[3, 7, 9, 0, 5, 8, 4, 2, 1, 6]) % 11 == d[3]
}

pub fn fr_person(d: &[u32]) -> bool {
    // Corsica is 2A and 2B.
    let department = match (d[5], d[6]) {
        (_, 0..=9) => [d[5], d[6]],
        (2, 10) => [1, 9],
        (2, 11) => [1, 8],
        _ => return false,
    };
    97 - number(&[&d[..5], &department, &d[7..13]].concat()) % 97 == number(&d[13..])
}

pub fn fr_tax(d: &[u32]) -> bool {
    d[0] <= 3 && number(&d[..10]) > 0 && number(&d[..10]) % 511 == number(&d[10..])
}

pub fn gb_insurance(d: &[u32]) -> bool {
    let prefix: String = d[..2].iter().map(|&value| letter(value)).collect();
    !prefix.contains(['D', 'F', 'I', 'Q', 'U', 'V'])
        && !prefix.ends_with('O')
        && !["BG", "GB", "KN", "NK", "NT", "TN", "ZZ"].contains(&prefix.as_str())
}

/// The capital with this value.
fn letter(value: u32) -> char {
    char::from_digit(value, 36).unwrap_or_default().to_ascii_uppercase()
}

pub fn gb_health(d: &[u32]) -> bool {
    weighted(d, &[10, 9, 8, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(11)
}

pub fn ie_person(d: &[u32]) -> bool {
    // A is 1 and W is 0.
    let last = d.get(8).map_or(0, |value| (value - 9) % 23);
    (weighted(&d[..7], &[8, 7, 6, 5, 4, 3, 2]) + last * 9) % 23 == (d[7] - 9) % 23
}

fn es_letter(number: u64) -> char {
    char::from(b"TRWAGMYFPDXBNJZSQVHLCKE"[(number % 23) as usize])
}

pub fn es_person(d: &[u32]) -> bool {
    es_letter(number(&d[..8])) == letter(d[8])
}

pub fn es_foreigner(d: &[u32]) -> bool {
    // X, Y and Z stand for 0, 1 and 2.
    es_letter(number(&[&[d[0] - 33], &d[1..8]].concat())) == letter(d[8])
}

pub fn pt_person(d: &[u32]) -> bool {
    d[0] != 0 && mod_11(&d[..8], &[9, 8, 7, 6, 5, 4, 3, 2]) == d[8]
}

pub fn it_person(d: &[u32]) -> bool {
    const ODD: [u32; 26] =
        [1, 0, 5, 7, 9, 13, 15, 17, 19, 21, 2, 4, 18, 20, 11, 3, 6, 8, 12, 14, 16, 10, 22, 25, 24, 23];
    let place = |value: u32| if value > 9 { value - 10 } else { value };
    let value = |(at, &value): (usize, &u32)| if at % 2 == 0 { ODD[place(value) as usize] } else { place(value) };
    d[..15].iter().enumerate().map(value).sum::<u32>() % 26 == d[15] - 10
}

/// Denmark stopped using a check digit, so this is only the date of birth.
pub fn dk_person(d: &[u32]) -> bool {
    is_day(two(d, 2), two(d, 0))
}

pub fn no_person(d: &[u32]) -> bool {
    // The day or the month is 40 higher for some.
    is_day(two(d, 2) % 40, two(d, 0) % 40)
        && weighted(&d[..10], &[3, 7, 6, 1, 8, 9, 4, 5, 2, 1]).is_multiple_of(11)
        && weighted(d, &[5, 4, 3, 2, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(11)
}

pub fn no_account(d: &[u32]) -> bool {
    weighted(&d[..10], &[6, 7, 8, 9, 4, 5]) % 11 == d[10]
}

pub fn se_person(d: &[u32]) -> bool {
    let d = &d[d.len() - 10..];
    // The day is 60 higher for who doesn't live there.
    is_day(two(d, 2), two(d, 4) % 60) && luhn(d)
}

pub fn fi_person(d: &[u32]) -> bool {
    // The sign between the date and the rest can be a letter.
    let rest = &d[d.len() - 4..];
    let place = number(&[&d[..6], &rest[..3]].concat()) % 31;
    is_day(two(d, 2), two(d, 0)) && b"0123456789ABCDEFHJKLMNPRSTUVWXY"[place as usize] == letter(rest[3]) as u8
}

pub fn is_person(d: &[u32]) -> bool {
    // The last digit is the century, and the day of an organisation is 40 higher.
    matches!(d[9], 0 | 9)
        && is_day(two(d, 2), two(d, 0) % 40)
        && weighted(&d[..9], &[3, 2, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(11)
}

/// Estonia and Lithuania.
pub fn baltic_person(d: &[u32]) -> bool {
    let check = match weighted(&d[..10], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 1]) % 11 {
        10 => weighted(&d[..10], &[3, 4, 5, 6, 7, 8, 9, 1, 2, 3]) % 11 % 10,
        check => check,
    };
    (d[0] == 9 || is_day(two(d, 3), two(d, 5))) && check == d[10]
}

pub fn lv_person(d: &[u32]) -> bool {
    // Newer numbers start with 32 and have no date.
    (d.starts_with(&[3, 2]) || is_day(two(d, 2), two(d, 0)))
        && (1 + weighted(&d[..10], &[10, 5, 8, 4, 2, 1, 6, 3, 7, 9])) % 11 % 10 == d[10]
}

pub fn pl_person(d: &[u32]) -> bool {
    // The month says the century too.
    is_day(two(d, 2) % 20, two(d, 4)) && weighted(d, &[1, 3, 7, 9, 1, 3, 7, 9, 1, 3, 1]).is_multiple_of(10)
}

pub fn pl_account(d: &[u32]) -> bool {
    mod_97([&d[2..], &[2, 5, 2, 1], &d[..2]].concat()) == 1
}

/// Czechia and Slovakia. Numbers from before 1954 have nine digits, and no check digit.
pub fn cz_person(d: &[u32]) -> bool {
    is_day(two(d, 2) % 50 % 20, two(d, 4))
        && if d.len() == 9 { two(d, 0) <= 53 } else { number(&d[..9]) % 11 % 10 == u64::from(d[9]) }
}

pub fn hu_person(d: &[u32]) -> bool {
    weighted(&d[..8], &[3, 7]) % 10 == d[8]
}

pub fn ro_person(d: &[u32]) -> bool {
    let check = weighted(&d[..12], &[2, 7, 9, 1, 4, 6, 3, 5, 8, 2, 7, 9]) % 11;
    d[0] != 0 && is_day(two(d, 3), two(d, 5)) && if check == 10 { 1 } else { check } == d[12]
}

pub fn bg_person(d: &[u32]) -> bool {
    let citizen =
        is_day(two(d, 2) % 20, two(d, 4)) && weighted(&d[..9], &[2, 4, 8, 5, 10, 9, 7, 3, 6]) % 11 % 10 == d[9];
    citizen || weighted(&d[..9], &[21, 19, 17, 13, 11, 9, 7, 3, 1]) % 10 == d[9]
}

/// The countries that were Yugoslavia.
pub fn yugoslav_person(d: &[u32]) -> bool {
    is_day(two(d, 2), two(d, 0)) && mod_11(&d[..12], &[7, 6, 5, 4, 3, 2]) == d[12]
}

pub fn gr_person(d: &[u32]) -> bool {
    is_day(two(d, 2), two(d, 0)) && luhn(d)
}

pub fn tr_person(d: &[u32]) -> bool {
    let first = (10 - weighted(&d[..9], &[3, 1]) % 10) % 10;
    d[0] != 0 && first == d[9] && (first + weighted(&d[..9], &[1])) % 10 == d[10]
}

pub fn ua_person(d: &[u32]) -> bool {
    weighted(&d[..9], &[10, 5, 7, 9, 4, 6, 10, 5, 7]) % 11 % 10 == d[9]
}

pub fn ru_person(d: &[u32]) -> bool {
    weighted(&d[..10], &[7, 2, 4, 10, 3, 5, 9, 4, 6, 8]) % 11 % 10 == d[10]
        && weighted(&d[..11], &[3, 7, 2, 4, 10, 3, 5, 9, 4, 6, 8]) % 11 % 10 == d[11]
}

pub fn ca_person(d: &[u32]) -> bool {
    !matches!(d[0], 0 | 8) && luhn(d)
}

pub fn mx_person(d: &[u32]) -> bool {
    // The Ñ comes after the N, so every letter behind it counts one higher.
    let values: Vec<_> = d[..17].iter().map(|&value| if value > 23 { value + 1 } else { value }).collect();
    let weights = [18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2];
    is_day(two(d, 6), two(d, 8)) && (weighted(&values, &weights) + d[17]).is_multiple_of(10)
}

pub fn mx_tax(d: &[u32]) -> bool {
    is_day(two(d, 6), two(d, 8))
}

pub fn mx_account(d: &[u32]) -> bool {
    (weighted(&d[..17], &[3, 7, 1]) + d[17]).is_multiple_of(10)
}

pub fn br_person(d: &[u32]) -> bool {
    mod_11(&d[..9], &[10, 9, 8, 7, 6, 5, 4, 3, 2]) == d[9]
        && mod_11(&d[..10], &[11, 10, 9, 8, 7, 6, 5, 4, 3, 2]) == d[10]
}

pub fn ar_person(d: &[u32]) -> bool {
    let check = match weighted(&d[..10], &[5, 4, 3, 2, 7, 6, 5, 4, 3, 2]) % 11 {
        0 => 0,
        1 => 9,
        rest => 11 - rest,
    };
    [20, 23, 24, 27, 30, 33, 34, 50, 51, 55].contains(&two(d, 0)) && check == d[10]
}

pub fn ar_account(d: &[u32]) -> bool {
    weighted(&d[..8], &[7, 1, 3, 9, 7, 1, 3, 1]).is_multiple_of(10)
        && weighted(&d[8..], &[3, 9, 7, 1, 3, 9, 7, 1, 3, 9, 7, 1, 3, 1]).is_multiple_of(10)
}

pub fn cl_person(d: &[u32]) -> bool {
    let (check, front) = d.split_last().expect("a format always has digits");
    let front: Vec<_> = front.iter().rev().copied().collect();
    // 10 is written as K.
    weighted(&front, &[9, 8, 7, 6, 5, 4]) % 11 == if *check == 20 { 10 } else { *check }
}

pub fn co_person(d: &[u32]) -> bool {
    let (check, front) = d.split_last().expect("a format always has digits");
    let front: Vec<_> = front.iter().rev().copied().collect();
    let rest = weighted(&front, &[3, 7, 13, 17, 19, 23, 29, 37, 41]) % 11;
    *check == if rest < 2 { rest } else { 11 - rest }
}

pub fn pe_person(d: &[u32]) -> bool {
    let rest = weighted(&d[..8], &[3, 2, 7, 6, 5, 4, 3, 2]) as usize % 11;
    [b"65432110987"[rest], b"KJIHGFEDCBA"[rest]].contains(&(letter(d[8]) as u8))
}

pub fn ec_person(d: &[u32]) -> bool {
    matches!(two(d, 0), 1..=24 | 30 | 50) && d[2] <= 6 && luhn(d)
}

pub fn uy_person(d: &[u32]) -> bool {
    weighted(d, &[2, 9, 8, 7, 6, 3, 4, 1]).is_multiple_of(10)
}

pub fn gt_person(d: &[u32]) -> bool {
    // Behind the check digit is the region.
    (1..=22).contains(&two(d, 9)) && weighted(&d[..8], &[2, 3, 4, 5, 6, 7, 8, 9]) % 11 % 10 == d[8]
}

pub fn au_person(d: &[u32]) -> bool {
    weighted(d, &[1, 4, 3, 7, 5, 8, 6, 9, 10]).is_multiple_of(11)
}

pub fn nz_person(d: &[u32]) -> bool {
    let (check, front) = d.split_last().expect("a format always has digits");
    let front = [&vec![0; 8 - front.len()], front].concat();
    let check_with = |weights: &[u32]| (11 - weighted(&front, weights) % 11) % 11;
    let first = check_with(&[3, 2, 7, 6, 5, 4, 3, 2]);
    (10_000_001..200_000_000).contains(&number(d))
        && *check == if first == 10 { check_with(&[7, 4, 3, 2, 5, 2, 7, 6]) } else { first }
}

pub fn jp_person(d: &[u32]) -> bool {
    mod_11(&d[..11], &[6, 5, 4, 3, 2, 7, 6, 5, 4, 3, 2]) == d[11]
}

pub fn cn_person(d: &[u32]) -> bool {
    let check = if d[17] == 33 { 10 } else { d[17] }; // X
    is_day(two(d, 10), two(d, 12))
        && (weighted(&d[..17], &[7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2]) + check) % 11 == 1
}

pub fn hk_person(d: &[u32]) -> bool {
    // With one letter, a space with the value 36 is in front.
    let d = if d.len() == 8 { &[&[36], d].concat() } else { d };
    weighted(d, &[9, 8, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(11)
}

pub fn tw_person(d: &[u32]) -> bool {
    let Some(region) = "ABCDEFGHJKLMNPQRSTUVXYWZIO".find(letter(d[0])) else { return false };
    let region = region as u32;
    (region / 10 + 1 + region * 9 + weighted(&d[1..], &[8, 7, 6, 5, 4, 3, 2, 1, 1])).is_multiple_of(10)
}

pub fn kr_person(d: &[u32]) -> bool {
    let check = (11 - weighted(&d[..12], &[2, 3, 4, 5, 6, 7, 8, 9]) % 11) % 10;
    // Numbers of foreigners have no check digit.
    is_day(two(d, 2), two(d, 4)) && (matches!(d[6], 5..=8) || check == d[12])
}

/// Malaysia has no check digit, so this is only the date of birth.
pub fn my_person(d: &[u32]) -> bool {
    is_day(two(d, 2), two(d, 4))
}

/// Indonesia has no check digit either, but starts with the province. The day is 40 higher for women.
pub fn id_person(d: &[u32]) -> bool {
    (11..=96).contains(&two(d, 0)) && is_day(two(d, 8), two(d, 6) % 40)
}

pub fn th_person(d: &[u32]) -> bool {
    !matches!(d[0], 0 | 9) && (11 - weighted(&d[..12], &[13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2]) % 11) % 10 == d[12]
}

/// The algorithm of Verhoeff.
pub fn in_person(d: &[u32]) -> bool {
    // The rotations and reflections of a pentagon.
    let multiply = |a: u32, b: u32| match (a / 5, b / 5) {
        (0, 0) => (a + b) % 5,
        (0, _) => (a + b) % 5 + 5,
        (_, 0) => (a - b) % 5 + 5,
        _ => (a + 5 - b) % 5,
    };
    let permute =
        |digit: u32, times: usize| (0..times).fold(digit, |digit, _| [1, 5, 7, 6, 2, 8, 3, 0, 9, 4][digit as usize]);
    d[0] > 1 && d.iter().rev().enumerate().fold(0, |sum, (at, &digit)| multiply(sum, permute(digit, at % 8))) == 0
}

pub fn mu_person(d: &[u32]) -> bool {
    is_day(two(d, 3), two(d, 1)) && weighted(d, &[14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1]).is_multiple_of(17)
}

pub fn za_person(d: &[u32]) -> bool {
    is_day(two(d, 2), two(d, 4)) && d[10] <= 1 && luhn(d)
}
