//! Shared protocols for the standard controls.

pub mod colorpicker;
pub mod combobox;
pub mod datetime;
pub mod disclosure;
pub mod pager;
pub mod pullrefresh;
pub mod searchfield;
pub mod stepper;

/// Private artwork used by Day controls, staged by the same pipeline as app vectors.
#[doc(hidden)]
pub mod vectors {
    use crate::VectorName;
    include!(concat!(env!("OUT_DIR"), "/day_vectors.rs"));
}
