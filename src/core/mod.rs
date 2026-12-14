//! Platform-independent parts of CatPod: the file index, the query language,
//! the search itself, the on-disk cache and NTFS journal parsing.

pub mod cache;
pub mod index;
pub mod query;
pub mod search;
pub mod usn;
