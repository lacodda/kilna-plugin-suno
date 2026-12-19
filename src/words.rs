//! What the plugin says, in the window's language: English, or Russian.

use crate::web::Failure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    En,
    Ru,
}

/// The Russian form that goes with a number: 1 дубль, 2 дубля, 5 дублей.
fn form<'a>(number: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    match (number % 10, number % 100) {
        (1, rest) if rest != 11 => one,
        (2..=4, rest) if !(12..=14).contains(&rest) => few,
        _ => many,
    }
}

impl Words {
    pub fn of(language: Option<&str>) -> Self {
        match language {
            Some(code) if code.starts_with("ru") => Self::Ru,
            _ => Self::En,
        }
    }

    fn say(self, en: &str, ru: &str) -> String {
        match self {
            Self::En => en.to_owned(),
            Self::Ru => ru.to_owned(),
        }
    }

    /// Why a run stopped.
    pub fn failed(self, failure: &Failure) -> String {
        match failure {
            Failure::SignedOut => self.say(
                "Not signed in to Suno, or the sign-in was withdrawn. Sign in under Settings - Plugins.",
                "Вход в Suno не выполнен или отозван. Войдите в «Настройки - Плагины».",
            ),
            Failure::Network(why) => self.say(
                &format!("Suno did not answer ({why}). Run it again: songs already being made are picked up, not paid for twice."),
                &format!("Suno не ответил ({why}). Запустите ещё раз: песни, которые уже делаются, подхватятся, второй раз платить не придётся."),
            ),
            Failure::Refused { code, message, .. } => match code.as_str() {
                "insufficient_credits" | "quota_exhausted" => self.say(
                    &format!("Suno has no credits left for this: {message}"),
                    &format!("В Suno не хватает кредитов: {message}"),
                ),
                "plan_required" | "feature_not_on_plan" => self.say(
                    &format!("Your Suno plan does not include this: {message}"),
                    &format!("Ваш тариф Suno этого не даёт: {message}"),
                ),
                _ => self.say(
                    &format!("Suno said no: {message}"),
                    &format!("Suno отказал: {message}"),
                ),
            },
            Failure::Local(said) => said.clone(),
        }
    }

    pub fn unknown(self, command: &str) -> String {
        self.say(
            &format!("kilna-plugin-suno does not know the command `{command}`."),
            &format!("kilna-plugin-suno не знает команды `{command}`."),
        )
    }

    pub fn no_folders(self) -> String {
        self.say(
            "kilna handed no folders: this kilna is older than 0.240, and cannot sign in to Suno.",
            "kilna не передала папок: эта kilna старше 0.240 и не умеет входить в Suno.",
        )
    }

    pub fn opening_browser(self) -> String {
        self.say(
            "Allow kilna on Suno's page in the browser…",
            "Разрешите доступ на странице Suno в браузере…",
        )
    }

    pub fn page_signed_in(self) -> String {
        self.say(
            "Signed in. You can close this page and go back to kilna.",
            "Вход выполнен. Страницу можно закрыть и вернуться в kilna.",
        )
    }

    pub fn sign_in_refused(self, why: &str) -> String {
        self.say(
            &format!("The sign-in was not given: {why}."),
            &format!("Вход не разрешён: {why}."),
        )
    }

    pub fn sign_in_timed_out(self) -> String {
        self.say(
            "Nobody signed in within nine minutes.",
            "За девять минут никто не вошёл.",
        )
    }

    /// What the account holds.
    pub fn balance(self, credits: u64, downloads: Option<u64>) -> String {
        let Some(downloads) = downloads else {
            return self.say(
                &format!("Credits left: {credits}."),
                &format!("Осталось кредитов: {credits}."),
            );
        };
        self.say(
            &format!("Credits left: {credits}; downloads left: {downloads}."),
            &format!("Осталось кредитов: {credits}, скачиваний: {downloads}."),
        )
    }

    pub fn no_style(self, roles: &str) -> String {
        self.say(
            &format!("There is no style prompt to send: none of the roles {roles} has a text."),
            &format!("Нет промпта стиля: ни в одной из ролей {roles} нет текста."),
        )
    }

    pub fn no_lyrics(self) -> String {
        self.say(
            "There are no lyrics to sing, and Instrumental is set to never.",
            "Нет текста песни, а «Инструментал» выключен в настройках.",
        )
    }

    pub fn style_too_long(self, length: usize, most: usize) -> String {
        self.say(
            &format!("The style prompt is {length} characters long, and Suno takes {most}. Nothing was sent."),
            &format!("В промпте стиля {length} знаков, а Suno берёт не больше {most}. Ничего не отправлено."),
        )
    }

    pub fn lyrics_too_long(self, length: usize, most: usize) -> String {
        self.say(
            &format!("The lyrics are {length} characters long, and Suno takes {most}. Nothing was sent."),
            &format!("В тексте песни {length} знаков, а Suno берёт не больше {most}. Ничего не отправлено."),
        )
    }

    pub fn sending(self) -> String {
        self.say("Sending it to Suno…", "Отправляю в Suno…")
    }

    pub fn picking_up(self) -> String {
        self.say(
            "Picking up the songs an earlier run ordered…",
            "Подхватываю песни, заказанные прошлым запуском…",
        )
    }

    pub fn making(self, songs: usize) -> String {
        let count = songs as u64;
        self.say(
            &format!("Suno is making {songs} songs…"),
            &format!(
                "Suno делает {songs} {}…",
                form(count, "песню", "песни", "песен")
            ),
        )
    }

    pub fn still_making(self) -> String {
        self.say(
            "Suno is still making the songs. Run it again in a few minutes: they are picked up, not paid for twice.",
            "Suno ещё делает песни. Запустите снова через несколько минут: они подхватятся, второй раз платить не придётся.",
        )
    }

    pub fn take(self, number: usize) -> String {
        self.say(&format!("Take {number}"), &format!("Дубль {number}"))
    }

    pub fn made(self, takes: usize, spent: Option<u64>) -> String {
        let count = takes as u64;
        let takes = self.say(
            &format!("{takes} take{}", if takes == 1 { "" } else { "s" }),
            &format!("{takes} {}", form(count, "дубль", "дубля", "дублей")),
        );
        match spent {
            Some(spent) => self.say(
                &format!("{takes} for {spent} credits."),
                &format!(
                    "{takes} за {spent} {}.",
                    form(spent, "кредит", "кредита", "кредитов")
                ),
            ),
            None => format!("{takes}."),
        }
    }

    pub fn one_failed(self, why: &str) -> String {
        self.say(
            &format!("One song did not come out: {why}."),
            &format!("Одна песня не получилась: {why}."),
        )
    }

    pub fn none_came_out(self, why: &str) -> String {
        self.say(
            &format!("No song came out: {why}."),
            &format!("Ни одной песни не получилось: {why}."),
        )
    }

    pub fn no_reason(self) -> String {
        self.say("Suno gave no reason", "Suno не назвал причины")
    }

    pub fn preparing(self) -> String {
        self.say("Suno is preparing the file…", "Suno готовит файл…")
    }

    pub fn downloading(self) -> String {
        self.say("Downloading the song…", "Скачиваю песню…")
    }

    pub fn still_preparing(self) -> String {
        self.say(
            "Suno is still preparing the file. Try again in a minute.",
            "Suno ещё готовит файл. Попробуйте через минуту.",
        )
    }

    pub fn no_downloads(self) -> String {
        self.say(
            "Suno has no downloads left for this account, and the song needs one. The take stays here: get it when the downloads are back, or download the song on suno.com.",
            "В Suno не осталось скачиваний, а этой песне нужно одно. Дубль останется здесь: заберите его, когда скачивания вернутся, или скачайте песню на suno.com.",
        )
    }

    pub fn no_clip(self) -> String {
        self.say(
            "The take does not say which song it is.",
            "Дубль не говорит, какая это песня.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_counts_agree_with_their_numbers() {
        assert_eq!(Words::Ru.made(2, Some(10)), "2 дубля за 10 кредитов.");
        assert_eq!(Words::Ru.made(1, Some(21)), "1 дубль за 21 кредит.");
        assert_eq!(Words::Ru.made(12, None), "12 дублей.");
        assert_eq!(Words::En.made(1, None), "1 take.");
    }

    #[test]
    fn the_window_s_language_is_spoken_and_english_otherwise() {
        assert_eq!(Words::of(Some("ru")), Words::Ru);
        assert_eq!(Words::of(Some("de")), Words::En);
        assert_eq!(Words::of(None), Words::En);
    }
}
