// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/schedule/schedule/src/delivery-history.ts
pub fn append_delivery(task: ScheduleTask, receipt: ScheduleDeliveryReceipt, bounds: DeliveryRetentionBounds) -> Required {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/delivery-history.ts
pub fn delivery_history_page(task: ScheduleTask, request: ScheduleDeliveryHistoryRequest, retention: DeliveryRetentionBounds) -> ScheduleDeliveryHistoryResult {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn schedule_id(value: String) -> ScheduleIdType {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn is_record(value: serde_json::Value) -> ValueIsRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn has_exact_keys(value: std::collections::HashMap<String, serde_json::Value>, expected: Vec<String>) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn schedule_title(title: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_stored_title(value: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_record_title(value: std::collections::HashMap<String, serde_json::Value>, expected: Vec<String>, message: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_id(value: serde_json::Value) -> ScheduleIdType {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_instant(value: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn instant_diagnostic(reason: InstantRejection) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn time_zone_error(reason: TimeZoneRejection, cause: serde_json::Value) -> ScheduleInputError {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn canonicalize_time_zone(value: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_local_at(value: LocalAtInput) -> LocalCalendarTime {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn local_calendar_diagnostic(reason: LocalCalendarRejection) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_local_at(parts: LocalCalendarTime, time_zone: String) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn future_instant(epoch: f64, now: f64) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_at_offset_instant(value: String) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_after_record(value: std::collections::HashMap<String, serde_json::Value>) -> AfterScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_at_record(value: std::collections::HashMap<String, serde_json::Value>) -> AtScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_every_record(value: std::collections::HashMap<String, serde_json::Value>) -> EveryScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn local_clock_time(value: String, selector: String) -> TemporalPlainTime {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn daily_time(value: String) -> TemporalPlainTime {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn weekly_time(value: String) -> TemporalPlainTime {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn rethrow_log_error(error: serde_json::Value) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_daily_record(value: std::collections::HashMap<String, serde_json::Value>) -> DailyScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn normalize_weekdays(weekdays: serde_json::Value) -> Vec<f64> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_weekly_record(value: std::collections::HashMap<String, serde_json::Value>) -> WeeklyScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_cron_record(value: std::collections::HashMap<String, serde_json::Value>) -> CronScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_schedule_record(value: serde_json::Value) -> ScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_every_occurrence(record: EveryOccurrenceInput, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn local_date(epoch: f64, time_zone: String) -> TemporalPlainDate {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn weekday_set(weekdays: Vec<f64>) -> WeekdayMatch {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn next_matching_target(time: TemporalPlainTime, time_zone: String, now: f64, matches: WeekdayMatch, after_date: TemporalPlainDate) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn latest_due_occurrence(time_zone: String, matches: WeekdayMatch, time: TemporalPlainTime, accepted_at: f64, saved_target: f64) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn accepted_decision(selector: String, accepted_at: f64) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn next_daily_target(time: TemporalPlainTime, time_zone: String, now: f64, after_date: TemporalPlainDate) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_daily_occurrence(record: DailyScheduleRecord, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn next_weekly_target(time: TemporalPlainTime, time_zone: String, weekdays: Vec<f64>, now: f64, after_date: TemporalPlainDate) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_weekly_occurrence(record: WeeklyScheduleRecord, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_cron_occurrence(record: CronScheduleRecord, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn is_recurring_schedule_record(record: ScheduleRecord) -> RecordIsRecurringScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_recurring_occurrence(record: RecurringScheduleRecord, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_after_schedule_record(id: ScheduleIdType, prompt: String, after_seconds: f64, now: f64, title: String) -> AfterScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_at_schedule_record(id: ScheduleIdType, prompt: String, at: AtInput, now: f64, title: String) -> AtScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_at_input(at: AtInput) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_every_schedule_record(id: ScheduleIdType, prompt: String, every_seconds: f64, now: f64, title: String) -> EveryScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_daily_schedule_record(id: ScheduleIdType, prompt: String, daily: DailyInput, now: f64, title: String) -> DailyScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_daily_input(daily: DailyInput) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_weekly_schedule_record(id: ScheduleIdType, prompt: String, weekly: WeeklyInput, now: f64, title: String) -> WeeklyScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_cron_schedule_record(id: ScheduleIdType, prompt: String, cron: CronInput, now: f64, title: String) -> CronScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_weekly_input(weekly: WeeklyInput) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn read_recurrence(result: RecurrenceResult) -> T {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn canonicalize_cron_expression(expression: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn parse_cron_input(cron: CronInput) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn render_reminder_framing(record: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn render_recurring_reminder_batch_framing(reminders: Vec<serde_json::Value>) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn first_record(id: ScheduleIdType, title: String, prompt: String, prepared: RRule, now: f64) -> RRuleScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn normalize_rrule(value: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn create_rrule_schedule_record(id: ScheduleIdType, title: String, prompt: String, rrule: String, now: f64) -> RRuleScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn update_rrule_schedule_record(current: RRuleScheduleRecord, change: serde_json::Value, now: f64, recompute: bool) -> RRuleScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn resolve_rrule_occurrence(record: RRuleScheduleRecord, accepted_at: f64) -> RecurringOccurrence {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn decode_rrule_schedule_record(value: serde_json::Value) -> RRuleScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/domain.ts
pub fn format_schedule_local_time(record: ScheduleRecord, instant: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn compare_entries(left: ScheduleCatalogEntry, right: ScheduleCatalogEntry) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn resolve_list_page(request: ScheduleListRequest) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn throw_remote_schedule_input(error: serde_json::Value) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn active_session_tasks(domain: Domain, session_id: SessionId) -> Vec<ScheduleTask> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn create_spec(spec: Option<ScheduleSessionCreateSpec>) -> ScheduleSessionCreateSpec {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn involved(actor_session_id: Option<SessionId>, target: ScheduleTarget, previous: Vec<SessionId>) -> Vec<SessionId> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn revised_at(task: ScheduleTask, now: f64) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/index.ts
pub fn revised_task(current: ScheduleTask, patch: SchedulePatch, target: Option<ScheduleTarget>, actor_session_id: Option<SessionId>, now: f64) -> ScheduleTask {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/runtime.ts
pub fn batch_session_of(task: ScheduleTask) -> Option<SessionIdType> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/storage.ts
pub fn default_session_id(id: ScheduleId) -> SessionId {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/update.ts
pub fn validate_timing(value: ScheduleTiming) -> ScheduleTiming {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/update.ts
pub fn create_schedule_record(id: ScheduleId, title: String, prompt: String, value: ScheduleTiming, now: f64) -> ScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/update.ts
pub fn timing_of(record: ScheduleRecord) -> ScheduleTiming {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/update.ts
pub fn normalized_timing(value: ScheduleTiming) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/schedule/schedule/src/update.ts
pub fn update_schedule_record(current: ScheduleRecord, patch: SchedulePatch, now: f64, resume: bool) -> ScheduleRecord {
    todo!("port exact TypeScript body from migration IR")
}
