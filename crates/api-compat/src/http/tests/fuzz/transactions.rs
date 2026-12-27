//! Fuzzing of the transactions people submit: real ones of mainnet, of both versions and well
//! made or not, with their bytes changed. Each is refused in the Gateway's words or handed to the
//! node, never a failure of this program.

use radixd_testdata::fuzz::{CASES, Rng, cases};

use super::super::committed_details;
use super::super::submit::{Api, accepted};
use super::super::*;

/// The epoch of the transactions that were refused when they were recorded.
const EPOCH: u64 = 370_181;

/// Real transactions, as hex: those mainnet committed and those its Gateway refused.
fn transactions() -> Vec<Vec<u8>> {
    let refused: Vec<Value> = serde_json::from_str(include_str!("../submit_refused.json")).unwrap();
    let committed = committed_details::recorded().cases;
    let committed = committed.iter().map(|case| &case["gateway"]["raw_hex"]);
    committed
        .chain(refused.iter().map(|case| &case["hex"]))
        .map(|hex| hex::decode(hex.as_str().unwrap()).unwrap())
        .collect()
}

/// `bytes` with up to four of them changed, put in, taken out, or a stretch of them repeated.
fn changed(rng: &mut Rng, bytes: &[u8], others: &[Vec<u8>]) -> Vec<u8> {
    let mut b = bytes.to_vec();
    for _ in 0..=rng.below(4) {
        // Not the first three: what they say is all that is read when they are not as they were.
        let at = 3 + rng.below(b.len().max(4) - 3);
        match rng.below(5) {
            0 if at < b.len() => b[at] = rng.byte(),
            1 if at < b.len() => b[at] ^= 1 << rng.below(8),
            2 if at < b.len() => {
                b.remove(at);
            }
            3 => {
                let other = &others[rng.below(others.len())];
                let from = rng.below(other.len());
                let to = other.len().min(from + rng.below(64));
                let at = at.min(b.len());
                b.splice(at..at, other[from..to].iter().copied());
            }
            _ => b.insert(at.min(b.len()), rng.byte()),
        }
    }
    b
}

#[tokio::test]
async fn whatever_the_transaction_it_is_refused_or_handed_on() {
    let real = transactions();
    for version in [3, 12] {
        assert!(real.iter().any(|of| of.get(2) == Some(&version)));
    }
    let api = Api::new(NetworkDefinition::mainnet(), EPOCH, &[accepted()]);
    let mut rng = Rng(0x5ca1_ab1e_0dd5_ba11);
    let mut read = 0;
    for i in 0..cases(CASES) {
        let hex = hex::encode(changed(&mut rng, &real[i % real.len()], &real));
        let (status, answer) = api.submit(&hex).await;
        assert!(status == 200 || status == 400, "{status} {answer}: {hex}");
        // Its bytes were still a transaction: what refused it was what it says.
        let message = answer["message"].as_str().unwrap_or_default();
        read += usize::from(message.starts_with("Invalid transaction: IntentValidationError"));
    }
    assert!(read > 100, "only {read} still read");
}
