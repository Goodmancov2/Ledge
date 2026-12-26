//! Signs files for release.sh. The private key is read from standard input and never written out here.
//!   sign new             prints a new private key, then its public key
//!   sign PURPOSE FILE    writes FILE.sig

use ed25519_compact::{KeyPair, Seed};
use std::io::Read;

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match &a[..] {
        [new] if new == "new" => {
            let seed = Seed::generate();
            println!("{}\n{}", hex(&seed[..]), hex(&KeyPair::from_seed(seed).pk[..]));
        }
        [purpose, file] => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).expect("the key on standard input");
            let s = s.trim();
            let seed: Vec<u8> = (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).expect("a hex key")).collect();
            let pair = KeyPair::from_seed(Seed::from_slice(&seed).expect("a 32 byte key"));
            let public = std::fs::read_to_string("update-key.pub").expect("update-key.pub");
            assert_eq!(hex(&pair.pk[..]), public.trim(), "this key doesn't belong to update-key.pub");
            let body = std::fs::read(file).expect("the file to sign");
            let sig = pair.sk.sign([purpose.as_bytes(), b"\n", &body[..]].concat(), None);
            std::fs::write(format!("{file}.sig"), hex(&sig[..])).expect("the signature");
        }
        _ => panic!("sign new | sign PURPOSE FILE"),
    }
}
