//! The decompressor: its rules one by one, whole and damaged streams, and codes made to be hard on the lanes. Every way it has to share
//! out its work is compared with another decoder.

mod lanes;
mod make;
mod reference;
mod rules;
mod streams;
