mod colorpicker;
mod combobox;
mod datetime;
mod disclosure;
mod searchfield;
pub(crate) fn register() {
    disclosure::register();
    disclosure::group::register();
    searchfield::register();
    combobox::register();
    datetime::register();
    colorpicker::register();
}
