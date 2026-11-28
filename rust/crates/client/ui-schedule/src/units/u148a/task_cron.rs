//! Localized Cron descriptions built from the shared time parser's immutable
//! fields, ported from `task-cron.ts`.

use super::cron::Cron;
use super::text::Translate;

/// One parsed cron field: its matched values, its Vixie star flag, and its coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronFieldView {
    /// Unique ascending matched values; Sunday 7 is folded onto 0.
    pub values: Vec<i32>,
    /// Whether the field text starts with `*` (Vixie's DOM_STAR/DOW_STAR test).
    pub starred: bool,
    /// Whether the matched set is every value the field can take.
    pub full: bool,
    /// Whether the field is a star field that matches every value.
    pub unrestricted: bool,
}

/// One parsed five-field cron expression in evaluation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCronView {
    pub minutes: CronFieldView,
    pub hours: CronFieldView,
    pub days_of_month: CronFieldView,
    pub months: CronFieldView,
    pub days_of_week: CronFieldView,
}

/// Parse one five-field cron expression in the dialect the Host accepts.
pub fn parse_cron_expression(expression: &str) -> Option<ParsedCronView> {
    let cron = Cron::parse(expression, "UTC").ok()?;
    let parsed = cron.fields();
    let fields: Vec<&str> = parsed.expression.split_whitespace().collect();
    let field = |values: &[i32], count: i32, index: usize| -> CronFieldView {
        let starred = fields[index].starts_with('*');
        let full = values.len() as i32 == count;
        CronFieldView {
            values: values.to_vec(),
            starred,
            full,
            unrestricted: starred && full,
        }
    };
    Some(ParsedCronView {
        minutes: field(&parsed.minutes, 60, 0),
        hours: field(&parsed.hours, 24, 1),
        days_of_month: field(&parsed.days_of_month, 31, 2),
        months: field(&parsed.months, 12, 3),
        days_of_week: field(&parsed.days_of_week, 7, 4),
    })
}

/// Most clock times the description spells out before it names minutes and hours instead.
const CRON_TIME_LIST_LIMIT: usize = 6;

const CRON_WEEKDAY_KEYS: [&str; 7] = [
    "frequency.weekday.1",
    "frequency.weekday.2",
    "frequency.weekday.3",
    "frequency.weekday.4",
    "frequency.weekday.5",
    "frequency.weekday.6",
    "frequency.weekday.7",
];

fn two_digits(value: i32) -> String {
    format!("{value:02}")
}

/// Split ascending values into runs of consecutive numbers.
fn consecutive_runs(values: &[i32]) -> Vec<Vec<i32>> {
    let mut runs: Vec<Vec<i32>> = Vec::new();
    for &value in values {
        match runs.last_mut() {
            Some(run) if run[run.len() - 1] + 1 == value => run.push(value),
            _ => runs.push(vec![value]),
        }
    }
    runs
}

/// Join one list of numbers with the localized list separator.
fn number_list(values: &[i32], t: &dyn Translate) -> String {
    values
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(&t.t0("cron.list.join"))
}

/// Render cron weekdays as localized names, collapsing a run of three or more
/// consecutive days into one range.
fn cron_weekday_text(values: &[i32], t: &dyn Translate) -> String {
    let join = t.t0("cron.list.join");
    let name = |day: i32| -> String {
        t.t(
            "cron.weekday.name",
            &[("weekday", t.t0(CRON_WEEKDAY_KEYS[(day - 1) as usize]))],
        )
    };
    let mut iso: Vec<i32> = values
        .iter()
        .map(|&value| if value == 0 { 7 } else { value })
        .collect();
    iso.sort_unstable();
    consecutive_runs(&iso)
        .iter()
        .map(|run| {
            if run.len() >= 3 {
                t.t(
                    "cron.weekday.range",
                    &[("from", name(run[0])), ("to", name(run[run.len() - 1]))],
                )
            } else {
                run.iter()
                    .map(|&day| name(day))
                    .collect::<Vec<_>>()
                    .join(&join)
            }
        })
        .collect::<Vec<_>>()
        .join(&join)
}

/// Localized month names (long form) for the eight built-in UI languages,
/// January through December. The oracle reads them through ICU; the tables
/// carry the same CLDR names for the supported languages.
pub fn month_name_long(locale: &str, month: i32) -> String {
    let language = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    let table: [&str; 12] = match language.as_str() {
        "zh" => [
            "一月",
            "二月",
            "三月",
            "四月",
            "五月",
            "六月",
            "七月",
            "八月",
            "九月",
            "十月",
            "十一月",
            "十二月",
        ],
        "ja" => [
            "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
        ],
        "es" => [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ],
        "fr" => [
            "janvier",
            "février",
            "mars",
            "avril",
            "mai",
            "juin",
            "juillet",
            "août",
            "septembre",
            "octobre",
            "novembre",
            "décembre",
        ],
        "de" => [
            "Januar",
            "Februar",
            "März",
            "April",
            "Mai",
            "Juni",
            "Juli",
            "August",
            "September",
            "Oktober",
            "November",
            "Dezember",
        ],
        "ru" => [
            "января",
            "февраля",
            "марта",
            "апреля",
            "мая",
            "июня",
            "июля",
            "августа",
            "сентября",
            "октября",
            "ноября",
            "декабря",
        ],
        "pt" => [
            "janeiro",
            "fevereiro",
            "março",
            "abril",
            "maio",
            "junho",
            "julho",
            "agosto",
            "setembro",
            "outubro",
            "novembro",
            "dezembro",
        ],
        _ => [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
    };
    table[(month - 1).clamp(0, 11) as usize].to_owned()
}

/// Name the months a rule restricts, or nothing when it matches every month.
fn cron_month_suffix(values: &[i32], locale: &str, t: &dyn Translate) -> String {
    if values.len() == 12 {
        return String::new();
    }
    let months = values
        .iter()
        .map(|&month| month_name_long(locale, month))
        .collect::<Vec<_>>()
        .join(&t.t0("cron.list.join"));
    t.t("cron.months", &[("months", months)])
}

/// Describe the days one parsed rule matches.
fn cron_day_text(parsed: &ParsedCronView, locale: &str, t: &dyn Translate) -> (bool, String) {
    let months = cron_month_suffix(&parsed.months.values, locale, t);
    let weekdays = cron_weekday_text(&parsed.days_of_week.values, t);
    let days = number_list(&parsed.days_of_month.values, t);
    let params: Vec<(&str, String)> = vec![
        ("days", days),
        ("weekdays", weekdays),
        ("months", months.clone()),
    ];
    let dom = &parsed.days_of_month;
    let dow = &parsed.days_of_week;
    if dom.starred || dow.starred {
        if dom.full && dow.full {
            return (
                months.is_empty(),
                t.t("cron.day.every", &[("months", months)]),
            );
        }
        if dom.full {
            return (false, t.t("cron.day.weekdays", &params));
        }
        if dow.full {
            return (false, t.t("cron.day.monthDays", &params));
        }
        return (false, t.t("cron.day.bothStarred", &params));
    }
    if dom.full || dow.full {
        return (
            months.is_empty(),
            t.t("cron.day.every", &[("months", months)]),
        );
    }
    (false, t.t("cron.day.both", &params))
}

/// Name a restricted hour set as a contiguous range or an explicit list.
fn cron_hour_text(values: &[i32], t: &dyn Translate) -> String {
    let hours: Vec<String> = values.iter().map(|&hour| two_digits(hour)).collect();
    let contiguous =
        hours.len() >= 2 && values[values.len() - 1] - values[0] == values.len() as i32 - 1;
    if contiguous {
        t.t(
            "cron.hours.range",
            &[
                ("from", hours[0].clone()),
                ("to", hours[hours.len() - 1].clone()),
            ],
        )
    } else {
        t.t(
            "cron.hours.list",
            &[("hours", hours.join(&t.t0("cron.list.join")))],
        )
    }
}

/// Read the uniform step of a field that covers its whole range.
fn cron_full_range_step(values: &[i32], min: i32, max: i32) -> Option<i32> {
    if values.len() < 2 {
        return None;
    }
    let first = values[0];
    if first != min {
        return None;
    }
    let step = values[1] - first;
    for index in 1..values.len() {
        if values[index] - values[index - 1] != step {
            return None;
        }
    }
    if values[values.len() - 1] + step > max {
        Some(step)
    } else {
        None
    }
}

/// Describe the times of day one parsed rule matches.
///
/// `interval` marks the phrases that state the repetition themselves; they read
/// as a whole sentence on their own and need the lower-case `joined` wording
/// when a day phrase precedes them.
fn cron_time_text(parsed: &ParsedCronView, t: &dyn Translate) -> (bool, String, String) {
    let step = if parsed.minutes.unrestricted {
        None
    } else {
        cron_full_range_step(&parsed.minutes.values, 0, 59)
    };
    if parsed.hours.unrestricted {
        if parsed.minutes.unrestricted {
            return (
                true,
                t.t0("cron.time.everyMinute"),
                t.t0("cron.time.joinedEveryMinute"),
            );
        }
        if let Some(step) = step {
            if step >= 2 {
                let params = [("step", step.to_string())];
                return (
                    true,
                    t.t("cron.time.everyMinutes", &params),
                    t.t("cron.time.joinedEveryMinutes", &params),
                );
            }
        }
        // One minute past every hour is the hour itself when that minute is zero.
        if parsed.minutes.values.len() == 1 && parsed.minutes.values[0] == 0 {
            return (
                true,
                t.t0("cron.time.everyHour"),
                t.t0("cron.time.joinedEveryHour"),
            );
        }
        let minutes = number_list(&parsed.minutes.values, t);
        return (
            false,
            t.t("cron.time.hourlyAt", &[("minutes", minutes.clone())]),
            t.t("cron.time.joinedHourlyAt", &[("minutes", minutes)]),
        );
    }
    let hours = cron_hour_text(&parsed.hours.values, t);
    if parsed.minutes.unrestricted {
        let text = t.t("cron.time.hoursEveryMinute", &[("hours", hours)]);
        return (false, text.clone(), text);
    }
    if let Some(step) = step {
        if step >= 2 {
            let text = t.t(
                "cron.time.hoursEveryMinutes",
                &[("hours", hours), ("step", step.to_string())],
            );
            return (false, text.clone(), text);
        }
    }
    // A zero minute over an evenly stepped hour set repeats whole hours.
    let hour_step = cron_full_range_step(&parsed.hours.values, 0, 23);
    if parsed.minutes.values.len() == 1
        && parsed.minutes.values[0] == 0
        && hour_step.is_some_and(|step| step >= 2)
    {
        let count = hour_step.unwrap_or(0).to_string();
        return (
            true,
            t.t("cron.time.everyNHours", &[("count", count.clone())]),
            t.t("cron.time.joinedEveryNHours", &[("count", count)]),
        );
    }
    let mut times: Vec<String> = Vec::new();
    for &hour in &parsed.hours.values {
        for &minute in &parsed.minutes.values {
            times.push(format!("{}:{}", two_digits(hour), two_digits(minute)));
        }
    }
    let text = if times.len() <= CRON_TIME_LIST_LIMIT {
        t.t(
            "cron.time.at",
            &[("times", times.join(&t.t0("cron.list.join")))],
        )
    } else {
        t.t(
            "cron.time.hoursAt",
            &[
                ("hours", hours),
                ("minutes", number_list(&parsed.minutes.values, t)),
            ],
        )
    };
    (false, text.clone(), text)
}

/// Describe one parsed cron expression as one localized sentence.
pub fn cron_preview(parsed: &ParsedCronView, t: &dyn Translate, locale: &str) -> String {
    let (every_day, day_text) = cron_day_text(parsed, locale, t);
    let (interval, time_text, joined) = cron_time_text(parsed, t);
    if every_day && interval {
        time_text
    } else {
        [day_text, joined].join(&t.t0("cron.part.join"))
    }
}

#[cfg(test)]
mod tests {
    use super::super::copy::ScheduleCopy;
    use super::*;

    fn t_en() -> ScheduleCopy {
        ScheduleCopy::manager("en")
    }

    fn t_zh() -> ScheduleCopy {
        ScheduleCopy::manager("zh")
    }

    fn parsed(expression: &str) -> ParsedCronView {
        parse_cron_expression(expression).expect("expression should parse")
    }

    /// Oracle vectors from `tests/task-cron.client.spec.ts`.
    #[test]
    fn oracle_preview_vectors() {
        let cases: [(&str, &str, &str); 29] = [
            ("0 9 * * 1-5", "Mon–Fri at 09:00", "周一至周五 09:00"),
            ("0 9 * * *", "Every day at 09:00", "每天 09:00"),
            ("*/15 * * * *", "Every 15 minutes", "每 15 分钟"),
            ("* * * * *", "Every minute", "每分钟"),
            ("0 9 * * 1,3", "Mon, Wed at 09:00", "周一、周三 09:00"),
            (
                "0 9 * * 1-3,6",
                "Mon–Wed, Sat at 09:00",
                "周一至周三、周六 09:00",
            ),
            ("0 9 * * 0", "Sun at 09:00", "周日 09:00"),
            ("0 9 * * 6,7", "Sat, Sun at 09:00", "周六、周日 09:00"),
            (
                "30 8 1 * *",
                "Day 1 of every month at 08:30",
                "每月 1 日 08:30",
            ),
            (
                "0 9 1,15 * *",
                "Day 1, 15 of every month at 09:00",
                "每月 1、15 日 09:00",
            ),
            (
                "0 9 1 3 *",
                "Day 1 of every month in March at 09:00",
                "每月 1 日（三月） 09:00",
            ),
            (
                "0 9 1 * 1",
                "Day 1 of every month or Mon at 09:00",
                "每月 1 日或周一 09:00",
            ),
            (
                "0 9 * 1,12 *",
                "Every day in January, December at 09:00",
                "每天（一月、十二月） 09:00",
            ),
            (
                "* 9-17 * * *",
                "Every day every minute during hours 09–17",
                "每天 09 至 17 点的每分钟",
            ),
            (
                "*/15 9-17 * * *",
                "Every day every 15 minutes during hours 09–17",
                "每天 09 至 17 点内每 15 分钟",
            ),
            (
                "0 9,15 * * *",
                "Every day at 09:00, 15:00",
                "每天 09:00、15:00",
            ),
            ("0,30 * * * *", "Every 30 minutes", "每 30 分钟"),
            ("0 * * * *", "Every hour", "每小时"),
            ("0 */2 * * *", "Every 2 hours", "每 2 小时"),
            ("0 * * * 1", "Mon every hour", "周一 每小时"),
            ("0 */2 * * 1", "Mon every 2 hours", "周一 每 2 小时"),
            (
                "0-30/15 * * * *",
                "Every day every hour at minute 0, 15, 30",
                "每天 每小时的第 0、15、30 分钟",
            ),
            (
                "5,20,35,50 * * * *",
                "Every day every hour at minute 5, 20, 35, 50",
                "每天 每小时的第 5、20、35、50 分钟",
            ),
            (
                "0,15,40 * * * *",
                "Every day every hour at minute 0, 15, 40",
                "每天 每小时的第 0、15、40 分钟",
            ),
            (
                "* 9 * * *",
                "Every day every minute during hours 09",
                "每天 09 点的每分钟",
            ),
            (
                "5,10,25,40,50 1,7,13 * * *",
                "Every day at minute 5, 10, 25, 40, 50 of hours 01, 07, 13",
                "每天 01、07、13 点的第 5、10、25、40、50 分钟",
            ),
            (
                "*/15 * * 3 *",
                "Every day in March every 15 minutes",
                "每天（三月） 每 15 分钟",
            ),
            (
                "0 9 1,2 * 1,3",
                "Day 1, 2 of every month or Mon, Wed at 09:00",
                "每月 1、2 日或周一、周三 09:00",
            ),
            ("0 9 1-31 * 1", "Every day at 09:00", "每天 09:00"),
        ];
        for (expression, english, chinese) in cases {
            assert_eq!(
                cron_preview(&parsed(expression), &t_en(), "en"),
                english,
                "en preview of {expression}"
            );
            assert_eq!(
                cron_preview(&parsed(expression), &t_zh(), "zh-CN"),
                chinese,
                "zh preview of {expression}"
            );
        }
    }

    #[test]
    fn every_minute_list_spelling() {
        let every_en: Vec<String> = (0..60).map(|v| v.to_string()).collect();
        let joined_en = every_en.join(", ");
        let every_zh: Vec<String> = (0..60).map(|v| v.to_string()).collect();
        let joined_zh = every_zh.join("、");
        assert_eq!(
            cron_preview(&parsed("0-59/1 * * * *"), &t_en(), "en"),
            format!("Every day every hour at minute {joined_en}")
        );
        assert_eq!(
            cron_preview(&parsed("0-59/1 * * * *"), &t_zh(), "zh-CN"),
            format!("每天 每小时的第 {joined_zh} 分钟")
        );
        assert_eq!(
            cron_preview(&parsed("0-59/1 9 * * *"), &t_en(), "en"),
            format!("Every day at minute {joined_en} of hours 09")
        );
    }

    #[test]
    fn star_flags() {
        let value = parsed("0 9 */2 * 1");
        assert!(value.days_of_month.starred);
        assert!(!value.days_of_month.full);
        assert!(!value.days_of_month.unrestricted);
        assert!(!value.days_of_week.starred);
        assert!(!parsed("0 9 1-31 * 1").days_of_month.starred);
        assert!(parsed("0 9 1-31 * 1").days_of_month.full);
        assert!(parsed("0 0 */1 * *").days_of_month.starred);
        assert!(parsed("0 0 */1 * *").days_of_month.unrestricted);
        assert!(parsed("*/1 * * * *").minutes.unrestricted);
        assert!(!parsed("0-59/1 * * * *").minutes.unrestricted);
    }

    #[test]
    fn conjunction_rules() {
        let conjunction = cron_preview(&parsed("0 9 */2 * 1"), &t_en(), "en");
        assert!(conjunction.contains(" and "), "{conjunction}");
        assert!(!conjunction.contains(" or "));
        assert!(cron_preview(&parsed("0 9 */2 * 1"), &t_zh(), "zh-CN").contains('且'));
        assert!(cron_preview(&parsed("0 9 1 * 1"), &t_en(), "en").contains(" or "));
    }

    #[test]
    fn rejects_invalid_expressions() {
        for expression in [
            "",
            " 0 9 * * *",
            "0 9 * *",
            "0 9 * * * *",
            "0,,1 * * * *",
            "a * * * *",
            "1-2-3 * * * *",
            "*5 * * * *",
            "*/0 * * * *",
            "*/99999999999999999999 * * * *",
            "99999999999999999999 * * * *",
            "5/2 * * * *",
            "10-20/0 * * * *",
            "60 * * * *",
            "10-70 * * * *",
            "0 24 * * *",
            "0 0 0 * *",
            "0 0 * 13 *",
            "0 0 * * 8",
            "30-10 * * * *",
            "0 20-9 * * *",
        ] {
            assert!(
                parse_cron_expression(expression).is_none(),
                "{expression} must be rejected"
            );
        }
    }

    #[test]
    fn field_values() {
        assert_eq!(parsed("1,20,45 * * * *").minutes.values, vec![1, 20, 45]);
        assert_eq!(parsed("0 9-11 * * *").hours.values, vec![9, 10, 11]);
        assert_eq!(parsed("*/15 * * * *").minutes.values, vec![0, 15, 30, 45]);
        assert_eq!(
            parsed("0 0 1-15/7 * *").days_of_month.values,
            vec![1, 8, 15]
        );
        assert_eq!(parsed("0 0 * 1,12 *").months.values, vec![1, 12]);
        assert_eq!(parsed("0 0 * * 7").days_of_week.values, vec![0]);
    }
}
