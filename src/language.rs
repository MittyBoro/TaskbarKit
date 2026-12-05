use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

static RUSSIAN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    #[default]
    System,
    English,
    Russian,
}

impl Preference {
    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "auto" => Some(Self::System),
            "en" => Some(Self::English),
            "ru" => Some(Self::Russian),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::System => "auto",
            Self::English => "en",
            Self::Russian => "ru",
        }
    }

    fn resolves_to_russian(self, langid: u16) -> bool {
        self == Self::Russian || self == Self::System && langid & 0x03ff == 0x19
    }

    pub fn activate(self) -> bool {
        let russian = self.resolves_to_russian(unsafe { GetUserDefaultUILanguage() });
        RUSSIAN.swap(russian, Ordering::Relaxed) != russian
    }
}

pub fn is_russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}

pub fn pick<T>(english: T, russian: T) -> T {
    if is_russian() { russian } else { english }
}

pub fn label(text: &str) -> &str {
    if is_russian() {
        return text;
    }
    match text {
        "Погода" => "Weather",
        "Подключение" => "Connection",
        "Аппаратный показатель" => "Hardware reading",
        "Заряд устройств" => "Device batteries",
        "Устройства по заряду" => "Devices by charge",
        "Сортировка" => "Sort order",
        "Вручную" => "Manual",
        "Сначала низкий заряд" => "Lowest charge first",
        "Сначала высокий заряд" => "Highest charge first",
        "Максимум устройств" => "Maximum devices",
        "Добавлять новые устройства" => "Add new devices",
        "Без ограничения" => "Unlimited",
        "Отступ" => "Spacer",
        "Сворачивание" => "Collapse widgets",
        "Музыка" => "Music",
        "Обновление" => "Refresh interval",
        "Источник" => "Source",
        "На панели" => "Display",
        "В два ряда" => "Two rows",
        "Температура" => "Temperature",
        "Загрузка, %" => "Load, %",
        "Частота" => "Clock speed",
        "ОЗУ" => "RAM",
        "Показывать значок" => "Show icon",
        "Показывать обложку" => "Show cover",
        "Показывать текст" => "Show text",
        "Вид" => "Layout",
        "Размер" => "Size",
        "Компонент" => "Component",
        "Показатель" => "Reading",
        "При нажатии" => "On click",
        "Две строки" => "Two lines",
        "Одна строка" => "One line",
        "Компактный" => "Compact",
        "Маленький" => "Small",
        "Крупный" => "Large",
        "Проценты" => "Percentage",
        "Текущее значение" => "Current value",
        "Текущее / максимум" => "Current / maximum",
        "5 минут" => "5 minutes",
        "15 минут" => "15 minutes",
        "30 минут" => "30 minutes",
        "1 час" => "1 hour",
        "Яндекс Погода" => "Yandex Weather",
        "Меню Bluetooth" => "Bluetooth menu",
        "Ничего" => "None",
        "Диспетчер задач · сеть" => "Task Manager · Network",
        "Диспетчер задач · ЦП" => "Task Manager · CPU",
        "Диспетчер задач · память" => "Task Manager · Memory",
        "Выкл." => "Off",
        "Вкл." => "On",
        "Занято / всего, ГБ" => "Used / total, GB",
        "Занято, %" => "Used, %",
        "Занято, ГБ" => "Used, GB",
        "Занятый объём" => "Used space",
        "Занято / всего" => "Used / total",
        "Значки и проценты" => "Icons and percentages",
        "Только значки" => "Icons only",
        "Иконка с зарядом" => "Battery fill",
        "Иконка с зарядом и процентом снизу" => {
            "Battery fill with percentage below"
        }
        "Частота / максимум" => "Clock speed / maximum",
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_windows_ui_languages_and_overrides() {
        assert!(Preference::System.resolves_to_russian(0x0419));
        assert!(!Preference::System.resolves_to_russian(0x0411));
        assert!(!Preference::English.resolves_to_russian(0x0419));
        assert!(Preference::Russian.resolves_to_russian(0x0409));
    }
}
