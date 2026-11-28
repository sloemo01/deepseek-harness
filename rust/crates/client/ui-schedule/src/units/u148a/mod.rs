//! Migration unit `u148a`: the schedule client surface of
//! `packages/client/ui-schedule` — cron/rrule timing arithmetic, frequency and
//! relative-time formatting, editor timing projections, catalog sources and the
//! native GPUI task-management views.

pub mod copy;
pub mod editor_timing;
pub mod cron;
#[rustfmt::skip]
pub mod locales_data;
pub mod model;
pub mod rrule;
pub mod schedule_format;
pub mod task_cron;
pub mod task_record;
pub mod text;

pub use cron::{Cron, CronFields, format_four_digit_year_instant, parse_instant_ms};
