//! Platform-independent Lite engine shared by the Windows and Android shells.
//! No OS APIs here: everything compiles and tests on any target.

pub mod adblock;
pub mod agent;
pub mod charset;
pub mod html;
pub mod storage;
pub mod url_util;
