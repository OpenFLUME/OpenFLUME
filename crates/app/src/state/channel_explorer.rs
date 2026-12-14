//! Channel value formatting and search (port of `channelExplorer.ts`): the pure
//! bits the Results tab needs.  The explorer's old pinned/primary policy was
//! replaced by the plot model (`result_plots`): a plot simply owns its channel
//! list.

use super::channels::ChannelDescriptor;
use super::format::{clamp_display_delta, format_sig, resolve_scale};
use super::units::{QuantityKind, UnitPreferences, base_unit};

/// One value in display units, honouring the unit preferences.
pub fn format_channel_value(
    value: f64,
    quantity: QuantityKind,
    prefs: Option<&UnitPreferences>,
    sig_figs: usize,
) -> String {
    super::format::format_with_unit(value, quantity, prefs, sig_figs)
}

/// Signed "current − baseline" delta in the channel's display unit, snapped to
/// `+0` below display resolution / floating-point noise.  Offset units (°C/°F)
/// are delta-safe: the display delta is exactly factor·Δsi.
pub fn format_channel_delta(
    current: f64,
    baseline: f64,
    quantity: QuantityKind,
    prefs: Option<&UnitPreferences>,
    sig_figs: usize,
) -> String {
    let unit_id = prefs.map_or_else(|| base_unit(quantity), |p| p.get(quantity));
    let scale = resolve_scale(&[current, baseline], quantity, Some(unit_id));
    let cur = scale.convert(current);
    let base = scale.convert(baseline);
    let delta = clamp_display_delta(cur - base, cur.abs().max(base.abs()), sig_figs);
    let sign = if delta >= 0.0 { "+" } else { "" };
    format!(
        "{sign}{} {}",
        format_sig(delta, sig_figs),
        scale.unit_label()
    )
}

/// Case-insensitive substring match over the channel label, element id, field
/// and entity kind; an empty query matches everything.
pub fn matches_query(d: &ChannelDescriptor, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    d.label.to_lowercase().contains(&q)
        || d.channel.id.to_lowercase().contains(&q)
        || d.element_label.to_lowercase().contains(&q)
        || d.channel.field.as_str().to_lowercase().contains(&q)
        || d.channel.entity.as_str().to_lowercase().contains(&q)
}
