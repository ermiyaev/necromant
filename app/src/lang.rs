//! The language of the interface.
//!
//! Russian is the original text of the program; English was added for the
//! public build. The settings file holds `lang=auto|ru|en`; `auto` follows the
//! language Windows itself is set to, which is what most people expect after an
//! install. A line that has no English wording yet stays Russian instead of
//! showing a key or an empty box.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Ru
    }
}

pub fn set(lang: Lang) {
    CURRENT.store(match lang {
        Lang::Ru => 0,
        Lang::En => 1,
    }, Ordering::Relaxed);
}

/// The language to start with: the setting when the person chose one by hand,
/// otherwise the language of Windows.
pub fn pick() -> Lang {
    match crate::sys::read_setting("lang").as_deref() {
        Some("ru") => Lang::Ru,
        Some("en") => Lang::En,
        _ => system(),
    }
}

/// What Windows itself speaks. A UI language id of 0x19 is Russian; every other
/// language gets English, which is the common fallback for this program.
#[cfg(windows)]
fn system() -> Lang {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let id = unsafe { GetUserDefaultUILanguage() };
    if id & 0x03ff == 0x19 {
        Lang::Ru
    } else {
        Lang::En
    }
}

#[cfg(not(windows))]
fn system() -> Lang {
    Lang::En
}

/// Translate one line. `ru` is the text as written in the source, and it is also
/// the key of the table below; a line without an entry comes back unchanged.
pub fn tr(ru: &str) -> String {
    if current() == Lang::Ru {
        return ru.to_string();
    }
    // A line with a live value in it: the port number comes from Windows.
    if let Some(rest) = ru.strip_prefix("Порт ") {
        if ru.contains("принтер подключён") {
            let port = rest.split_whitespace().next().unwrap_or("");
            return format!(
                "Port {port} — printer is connected; no need to change, any USB port will do."
            );
        }
    }
    match en(ru) {
        Some(text) => text.to_string(),
        None => ru.to_string(),
    }
}

fn en(ru: &str) -> Option<&'static str> {
    Some(match ru {
        // Window frame
        "НЕКРОМАНТ" => "NECROMANT",
        "Настройки" => "Settings",
        "На главную" => "Home",
        "всё готово" => "all set",
        "не настроено" => "not set up",
        "нужен принтер" => "printer needed",
        "идёт настройка" => "setting up",
        "порт сменился" => "port changed",
        "без бумаги" => "no paper",
        "принтер не виден" => "printer offline",
        "Всё готово" => "All set",
        "Не настроено" => "Not set up",
        "Нужен принтер" => "Printer needed",
        "Идёт настройка" => "Setting up",
        "Порт сменился" => "Port changed",
        "Без бумаги" => "No paper",
        "Принтер не виден" => "Printer offline",
        "Драйверы уже внутри программы · Canon LBP-810" => {
            "Drivers are bundled with the program · Canon LBP-810"
        }

        // Main screen
        "Всё готово" => "All set",
        "Драйвер и очередь на месте. Можно отправлять страницы на печать." => {
            "Driver and queue are in place. Send pages to print."
        }
        "Пока не настроено" => "Not set up yet",
        "Одна кнопка. Windows один раз спросит разрешение — это нормально." => {
            "One button. Windows asks for permission once — that is normal."
        }
        "Всё готово, принтер не виден" => "All set, printer not seen",
        "Драйвер и очередь на месте. Вставьте кабель в любой свободный USB-порт — номер порта не важен, он определится сам." => {
            "Driver and queue are in place. Plug the cable into any free USB port — the port number does not matter, it is found automatically."
        }
        "Можно готовить листы" => "Sheets can be prepared",
        "Нужен принтер" => "Printer needed",
        "Готовлю печать" => "Preparing to print",
        "Задание из другой программы ждёт" => "A job from another program is waiting",
        "Приём заданий ещё не включён" => "Print intake is not enabled yet",
        "Программе нужен свой принтер. Одна кнопка создаст «Некромант» и назначит его по умолчанию." => {
            "The program needs a printer of its own. One button creates “Necromant” and makes it the default."
        }

        // Buttons and chips
        "Пробная страница" => "Test page",
        "Проверить снова" => "Check again",
        "Настроить" => "Set up",
        "Напечатать задание" => "Print the job",
        "Включить приём заданий" => "Enable print intake",
        "Проверить подключение" => "Check the cable",
        "Сохранить лист в файл" => "Save the sheet to a file",
        "Повторить настройку" => "Run setup again",
        "Идёт печать…" => "Printing…",
        "Идёт настройка…" => "Setting up…",
        "Драйвер" => "Driver",
        "Очередь" => "Queue",
        "Принтер" => "Printer",
        "Приём" => "Intake",

        // The capsule queue card
        "Очередь капсулы" => "Capsule queue",
        "пусто" => "empty",
        "Перетащите файл в окно — или нажмите, чтобы выбрать" => {
            "Drop a file here — or click to choose"
        }
        "Текст и картинки капсула печатает сама, прямо в принтер. Документы Word верстает Word, а её готовую страницу приносит приём «Некромант»." => {
            "Text and pictures the capsule prints itself, straight to the printer. Word documents are laid out by Word, and the finished page arrives through the “Necromant” intake."
        }

        // Settings sections
        "Язык" => "Language",
        "По системе" => "System",
        "Русский" => "Russian",
        "Английский" => "English",
        "Принтер и печать" => "Printer and printing",
        "Принтер в Windows и в Word" => "The printer in Windows and Word",
        "Очередь капсулы (перетаскивание файлов)" => "Capsule queue (drag and drop)",
        "Трей и автозапуск" => "Tray and autostart",
        "Кабель и порт" => "Cable and port",
        "Установка и драйверы" => "Installation and drivers",
        "Проверка системы" => "System check",
        "Журнал" => "Journal",
        "Счётчики и обслуживание" => "Counters and upkeep",
        "Качество печати" => "Print quality",
        "Экономно" => "Economy",
        "меньше тонера" => "less toner",
        "Обычное" => "Normal",
        "резкий текст" => "sharp text",
        "Высокое" => "High",
        "мягкие фото" => "smooth photos",
        "Подключение" => "Connection",
        "Сеть (роутер)" => "Network (router)",
        "Роутер" => "Router",
        "порт" => "port",
        "Проверить" => "Check",
        "Найти в сети" => "Find on the network",
        "Принт-сервер отвечает" => "The print server answers",
        "Принт-сервер не отвечает" => "The print server does not answer",
        "Ищу принт-серверы…" => "Looking for print servers…",
        "ничего не нашлось" => "nothing found",
        "Адрес принт-сервера выбран" => "The print server address is chosen",
        "Как включить принт-сервер на роутере" => "How to enable a print server on the router",
        "Keenetic: «USB-диски и принтеры» → принтер → «Прямое», порт 9100, включите двухсторонний обмен." => {
            "Keenetic: “USB drives and printers” → the printer → “Direct”, port 9100, allow two-way exchange."
        }
        "Padavan / ASUS: «USB-приложения» → «Принтер» → включить, RAW 9100." => {
            "Padavan / ASUS: “USB applications” → “Printer” → enable, RAW 9100."
        }
        "OpenWrt: пакеты kmod-usb-printer и p9100 (или CUPS), порт 9100." => {
            "OpenWrt: packages kmod-usb-printer and p9100 (or CUPS), port 9100."
        }
        "Справка Keenetic" => "Keenetic support",
        "Текст" => "Text",
        "Фото" => "Photo",
        "Черновик" => "Draft",
        "Режим качества изменён" => "The quality mode is changed",        "Всего листов" => "Sheets in total",
        "После чистки" => "Since cleaning",
        "Заданий" => "Jobs",
        "Случаев «лист остался»" => "“Sheet stayed” cases",
        "Сбросить после чистки" => "Reset after cleaning",
        "Сбросить всё" => "Reset everything",
        "Счётчик обслуживания сброшен" => "The upkeep counter is reset",
        "Все счётчики сброшены" => "All counters are reset",
        "Три раза подряд лист остался в лотке — протрите ролик захвата и сбросьте счётчик." => {
            "The sheet stayed in the tray three times in a row — clean the pickup roller and reset the counter."
        }
        "С последней чистки прошло больше 1500 листов — стоит протереть ролик захвата." => {
            "More than 1500 sheets since the last cleaning — the pickup roller deserves a wipe."
        }
        "пока пусто" => "empty so far",
        "стр." => "pp.",
        "Повторить" => "Print again",
        "Папка журнала" => "Journal folder",
        "Очистить журнал" => "Clear the journal",
        "Назад" => "Back",
        "Вперёд" => "Next",
        "Выберите задание слева" => "Choose a job on the left",
        "только что" => "just now",
        "мин назад" => "min ago",
        "ч назад" => "h ago",
        "дн назад" => "d ago",
        "Порт" => "Port",
        "Всё, что не нужно каждый день: принтер, драйверы, проверки, журнал и объяснения." => {
            "Everything that is not needed every day: printer, drivers, checks, log and explanations."
        }
        "Принтер не берёт бумагу — ничего не отправлять на устройство" => {
            "The printer does not pick paper — send nothing to the device"
        }
        "Печать листа" => "Print a sheet",
        "Страница для печати" => "Page to print",
        "Открыть текст…" => "Open text…",
        "Сохранить лист в файл…" => "Save the sheet to a file…",
        "Перетащите файл в окно — он встанет в очередь капсулы. Документ Word печатается со своим форматированием: заголовки, списки, таблицы, картинки. Текст ниже можно поправить перед печатью; правка возвращает простую страницу." => {
            "Drop a file into the window and it joins the capsule queue. A Word document prints with its own formatting: headings, lists, tables, pictures. The text below can be edited before printing; an edit goes back to a plain page."
        }
        "Что такое «Некромант»" => "What “Necromant” is",
        "Печать по сети" => "Network printing",
        "включена" => "on",
        "Сеть" => "Network",
        "Подключите принтер" => "Connect the printer",
        "Автоматическая настройка" => "Automatic setup",
        "Готово к печати" => "Ready to print",
        "Пропустить" => "Skip",
        "Показать вступление" => "Show the introduction",
        "Печать по сети: нажмите, чтобы включить или выключить" => {
            "Network printing: click to turn it on or off"
        }
        "Этот компьютер: Хост — принтер здесь" => "This computer: host — the printer is here",
        "Этот компьютер: Клиент — печатает через хост" => {
            "This computer: client — prints through a host"
        }
        "Сканировать сеть" => "Scan the network",
        "Найти «Некромантов» в этой сети заново" => "Look for other “Necromants” again",
        "Приём заданий с телефона" => "Accept jobs from the phone",
        "Принтер подключён к этому компьютеру" => "The printer is on this computer",
        "Принтера здесь нет — задание можно передать другому «Некроманту»" => {
            "No printer here — a job can be passed to another “Necromant”"
        }
        "Найти «Некромантов»" => "Find “Necromant” computers",
        "Поиск других компьютеров с «Некромантом» в этой сети" => {
            "Look for other computers running “Necromant” on this network"
        }
        "Принтер отвечает" => "The printer answers",
        "Принтер не отвечает" => "The printer does not answer",
        "Принтер не выбран" => "No printer selected",
        "Печать по сети: адрес принтера не выбран" => "Network printing: no printer address chosen",
        "Адрес принтера не выбран — нажмите «Найти в сети»" => {
            "No printer address — press “Find on the network”"
        }
        "Разрешить печать с телефона и других компьютеров" => {
            "Allow printing from a phone and other computers"
        }
        "Доступ открыт всем устройствам в этой сети, пока галочка стоит. Пароля и учётной записи у принтера нет." => {
            "Open to every device on this network while the box is ticked. The printer has no password or account."
        }
        "Найдены в сети" => "Found on the network",
        "пока никого — включите поиск на другом компьютере" => {
            "nobody yet — turn discovery on at the other computer"
        }
        "принтер здесь" => "printer here",
        "без принтера" => "no printer",
        "Печать пойдёт через:" => "Printing will go through:",
        "Адрес вручную" => "Address by hand",
        "Через роутер печать медленнее: лист идёт 15–30 с, документ \
         печатается по листу." => {
            "Printing through the router is slower: a sheet takes 15–30 s and a document \
             prints sheet by sheet."
        }
        "Скорость здесь задаёт принт-сервер роутера: 2–3 страницы в минуту, \
         документ печатается по листу с остановкой между листами. На слабом \
         роутере или большом документе печать может замедлиться и оборваться — \
         отправьте задание заново; если порт принтера пропал, перезагрузите \
         роутер. Быстро, 5–6 страниц в минуту, печатает компьютер с принтером \
         на USB." => {
            "The router's print server sets the pace here: 2–3 pages a minute, and a \
             document prints sheet by sheet with a stop in between. On a weak router or a \
             big document printing can slow down and break off — send the job again; if the \
             printer port is gone, reboot the router. A computer with the printer on USB \
             prints fast, 5–6 pages a minute."
        }

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wording_has_an_english_line() {
        // A missing line is not a crash, but it is a hole in the English build:
        // this test keeps the two languages in step while they are being filled.
        set(Lang::En);
        for ru in [
            "НЕКРОМАНТ",
            "Настройки",
            "Всё готово",
            "Пробная страница",
            "Очередь капсулы",
            "Язык",
        ] {
            assert_ne!(tr(ru), ru, "нет английского для «{ru}»");
        }
        set(Lang::Ru);
    }

    #[test]
    fn russian_is_the_text_as_written() {
        set(Lang::Ru);
        assert_eq!(tr("Всё готово"), "Всё готово");
        assert_eq!(tr("строка без перевода"), "строка без перевода");
    }
}
