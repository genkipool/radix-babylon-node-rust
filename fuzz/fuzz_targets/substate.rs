//! One substate's bytes straight into `ingest`'s byte decoders: the first 30 bytes name the node
//! (its entity type picks the decoders' paths), the next byte says how long the key is.
#![no_main]

use libfuzzer_sys::fuzz_target;
use radix_common::prelude::NodeId;

fuzz_target!(|data: &[u8]| {
    let Some((node, rest)) = data.split_first_chunk::<30>() else {
        return;
    };
    let Some((&key_len, rest)) = rest.split_first() else {
        return;
    };
    let (key, value) = rest.split_at(usize::from(key_len).min(rest.len()));
    radixd_fuzz::all(&NodeId(*node), key, value);
});
