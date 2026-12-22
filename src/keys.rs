//! Stable message keys and the embedded English and Russian CLI catalogs.

pub(crate) struct Message {
    pub arguments: usize,
    pub en: &'static str,
    pub ru: &'static str,
}

// Keep the key, required argument count, and both translations in one entry.
macro_rules! catalog {
    ($($name:ident => ($key:literal, $arguments:literal, $en:literal, $ru:literal),)+) => {
        $(pub const $name: &str = $key;)+

        pub(crate) fn message(key: &str) -> Option<&'static Message> {
            match key {
                $($name => Some(&Message { arguments: $arguments, en: $en, ru: $ru }),)+
                _ => None,
            }
        }

        #[cfg(test)]
        pub(crate) const ALL: &[&str] = &[$($name),+];
    };
}

catalog! {
    UNKNOWN_ERROR => ("unknown_error", 0, "An unknown error occurred", "Произошла неизвестная ошибка"),
    CLI_ERROR => ("cli_error", 1, "Error: {0}", "Ошибка: {0}"),
    CLI_INVALID_ARGUMENTS => ("cli_invalid_arguments", 1, "invalid arguments: {0}", "неверные аргументы: {0}"),
    CLI_USAGE_HINT => ("cli_usage_hint", 0, "Use --help for usage.", "Для справки используйте --help."),
    CLI_WARNING => ("cli_warning", 1, "Warning: {0}", "Предупреждение: {0}"),
    USAGE_UNKNOWN_COMMAND => ("usage_unknown_command", 0, "unknown command", "неизвестная команда"),
    USAGE_UNEXPECTED_ARGUMENT => ("usage_unexpected_argument", 0, "unexpected argument", "лишний аргумент"),
    USAGE_MISSING_ARGUMENT => ("usage_missing_argument", 2, "{0} requires {1}", "укажите {1} для команды {0}"),
    USAGE_MISSING_OPTION_VALUE => ("usage_missing_option_value", 0, "an option is missing its value", "не указано значение параметра"),
    USAGE_NON_UTF8_OPTION_VALUE => ("usage_non_utf8_option_value", 0, "option value must be UTF-8", "значение параметра должно быть в UTF-8"),
    USAGE_UNKNOWN_OR_REPEATED_OPTION => ("usage_unknown_or_repeated_option", 0, "unknown or repeated option", "неизвестный или повторный параметр"),
    USAGE_INVALID_SIZE_SYNTAX => ("usage_invalid_size_syntax", 0, "expected WIDTHxHEIGHT", "укажите размер в формате WIDTHxHEIGHT"),
    USAGE_INVALID_WIDTH => ("usage_invalid_width", 0, "invalid width", "некорректная ширина"),
    USAGE_INVALID_HEIGHT => ("usage_invalid_height", 0, "invalid height", "некорректная высота"),
    USAGE_INVALID_FPS => ("usage_invalid_fps", 0, "invalid frame rate", "некорректная частота кадров"),
    USAGE_SIZE_OUT_OF_RANGE => ("usage_size_out_of_range", 0, "size must be WIDTHxHEIGHT, each in 1..8192", "ширина и высота должны быть в диапазоне от 1 до 8192"),
    USAGE_FPS_OUT_OF_RANGE => ("usage_fps_out_of_range", 0, "frame rate must be in 1..240", "частота должна быть от 1 до 240 кадров в секунду"),
    USAGE_INVALID_INPUT_FORMAT => ("usage_invalid_input_format", 0, "invalid FFmpeg input pixel format", "некорректный входной формат пикселей FFmpeg"),
    USAGE_INVALID_OUTPUT_EXTENSION => ("usage_invalid_output_extension", 0, "the output path must end in .png", "выходной файл должен иметь расширение .png"),

    DEVICE_RELATIVE_PATH => ("device_relative_path", 0, "use an absolute /dev/videoN or /dev/v4l/... path", "укажите абсолютный путь /dev/videoN или /dev/v4l/..."),
    DEVICE_NOT_VIDEO_NODE => ("device_not_video_node", 0, "the selected path is not a V4L2 video node", "выбранный путь не указывает на видеоустройство V4L2"),
    DEVICE_NOT_CHARACTER_DEVICE => ("device_not_character_device", 0, "the selected path is not a character device", "выбранный путь не указывает на символьное устройство"),
    DEVICE_NOT_FOUND => ("device_not_found", 0, "the selected device was not found. Run list to check available devices", "выбранное устройство не найдено. Проверьте доступные устройства командой list"),
    DEVICE_ACCESS_DENIED => ("device_access_denied", 0, "permission denied when using the selected device", "нет прав доступа к выбранному устройству"),
    DEVICE_INSPECTION_FAILED => ("device_inspection_failed", 0, "could not inspect the selected device", "не удалось проверить выбранное устройство"),
    DEVICE_CAPABILITIES_INVALID => ("device_capabilities_invalid", 0, "could not read the device capability report. Run probe to inspect the diagnostic output", "не удалось разобрать возможности устройства. Проверьте вывод диагностики командой probe"),
    DEVICE_BUSY => ("device_busy", 0, "device is busy. Close other applications using it and retry", "устройство занято. Закройте использующие его приложения и повторите попытку"),
    DEVICE_DISCONNECTED => ("device_disconnected", 0, "selected device is no longer available. Reconnect it and select it again", "выбранное устройство стало недоступно. Подключите его и выберите снова"),

    IO_READ_DIRECTORY_FAILED => ("io_read_directory_failed", 0, "could not read the device directory", "не удалось прочитать каталог устройств"),
    IO_READ_ENTRY_FAILED => ("io_read_entry_failed", 0, "could not read an entry in the device directory", "не удалось прочитать запись каталога устройств"),
    IO_RESOLVE_PATH_FAILED => ("io_resolve_path_failed", 0, "could not resolve a device path", "не удалось определить путь к устройству"),
    IO_INSPECT_PATH_FAILED => ("io_inspect_path_failed", 0, "could not inspect a device path", "не удалось проверить путь к устройству"),

    TOOL_CHECKS_FAILED => ("tool_checks_failed", 0, "required tool checks failed (v4l-utils, ffmpeg, coreutils)", "не пройдена проверка необходимых утилит (v4l-utils, ffmpeg, coreutils)"),
    TOOL_START_FAILED => ("tool_start_failed", 1, "could not start {0} via GNU timeout (coreutils)", "не удалось запустить {0} через GNU timeout (coreutils)"),
    TOOL_TIMEOUT => ("tool_timeout", 1, "{0} timed out", "превышено время ожидания {0}"),
    TOOL_TERMINATED => ("tool_terminated", 1, "{0} was terminated", "работа {0} прервана"),
    TOOL_UNAVAILABLE => ("tool_unavailable", 1, "could not start {0}. Check its installation", "не удалось запустить {0}. Проверьте, что утилита установлена"),
    TOOL_FAILED => ("tool_failed", 1, "{0} failed", "сбой при работе {0}"),

    CAPTURE_UNSUPPORTED_MODE => ("capture_unsupported_mode", 0, "capture mode is unsupported. Run probe to check available modes", "режим захвата не поддерживается. Проверьте доступные режимы командой probe"),
    CAPTURE_MISSING_PNG_HEADER => ("capture_missing_png_header", 0, "FFmpeg did not return a PNG header", "FFmpeg не вернул заголовок PNG"),
    CAPTURE_INVALID_PNG_DIMENSIONS => ("capture_invalid_png_dimensions", 0, "invalid PNG dimensions", "некорректные размеры PNG"),
    CAPTURE_OUTPUT_EXISTS => ("capture_output_exists", 1, "output already exists: {0}. Choose a new output path", "файл {0} уже существует. Выберите новый путь сохранения"),
    CAPTURE_INSPECT_OUTPUT_FAILED => ("capture_inspect_output_failed", 1, "could not check the output path for {0}", "не удалось проверить путь сохранения файла {0}"),
    CAPTURE_CREATE_OUTPUT_FAILED => ("capture_create_output_failed", 1, "could not create {0}", "не удалось создать файл {0}"),
    CAPTURE_WRITE_OUTPUT_FAILED => ("capture_write_output_failed", 1, "could not write {0}", "не удалось записать файл {0}"),
    CAPTURE_OUTPUT_ACCESS_DENIED => ("capture_output_access_denied", 1, "permission denied when saving {0}", "нет прав для сохранения файла {0}"),
    CAPTURE_OUTPUT_DIRECTORY_MISSING => ("capture_output_directory_missing", 1, "the destination directory for {0} does not exist", "каталог для сохранения файла {0} не существует"),
    CAPTURE_OUTPUT_NOT_A_DIRECTORY => ("capture_output_not_a_directory", 1, "the destination path for {0} contains an entry that is not a directory", "в пути сохранения файла {0} вместо каталога указан файл"),
    CAPTURE_OUTPUT_NO_SPACE => ("capture_output_no_space", 1, "not enough disk space to save {0}", "недостаточно места для сохранения файла {0}"),
    CAPTURE_OUTPUT_FILE_TOO_LARGE => ("capture_output_file_too_large", 1, "file too large when saving {0}", "размер файла {0} превышает разрешённый предел"),
    CAPTURE_CLEANUP_FAILED => ("capture_cleanup_failed", 0, "Could not remove the incomplete output. Check the destination", "Не удалось удалить неполный файл. Проверьте каталог сохранения"),
    CAPTURE_SIZE_ADJUSTED => ("capture_size_adjusted", 2, "driver returned a different size from the requested mode ({0} → {1})", "драйвер изменил запрошенный размер с {0} на {1}"),
}
