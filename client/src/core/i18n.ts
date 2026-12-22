import en from "../../../locales/en.json";
import ru from "../../../locales/ru.json";

export type Lang = "en" | "ru";
const dictionaries: Record<Lang, Record<string, string>> = { en, ru };

export function translate(lang: Lang, key: string, args: (string | number)[] = []): string {
    const dict = dictionaries[lang];
    const template = dict[key];
    if (template === undefined) return dict.unknown_error;
    const used = new Set<number>();
    const translated = template.replace(/\{(\d+)\}/g, (_match, slot: string) => {
        const index = Number(slot);
        used.add(index);
        return index < args.length ? String(args[index]) : "";
    });
    return used.size === args.length && [...used].every(index => index < args.length)
        ? translated
        : dict.unknown_error;
}
