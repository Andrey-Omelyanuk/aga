"""Числа, знаки и латиница — русскими словами: Silero всё, кроме кириллицы,
молча пропускает, и «осталось 3 экрана в main» звучит как «осталось экрана в».

Слово не из словаря читается по буквам, если это сокращение (`API`), иначе — по
правилам, приблизительно.
"""

import re

from num2words import num2words

MONTHS = (
    "января февраля марта апреля мая июня июля августа сентября октября ноября декабря"
).split()

# Знак при числе: формы для 1, 2 и 5.
UNITS = {
    "%": ("процент", "процента", "процентов"),
    "₽": ("рубль", "рубля", "рублей"),
    "$": ("доллар", "доллара", "долларов"),
    "€": ("евро", "евро", "евро"),
    "£": ("фунт", "фунта", "фунтов"),
    "°": ("градус", "градуса", "градусов"),
}
SIGNS = {"№": "номер", "+": "плюс", "=": "равно", "&": "и", **{k: v[2] for k, v in UNITS.items()}}

# Окончание порядкового числа: род и падеж.
ORDINALS = {
    "й": ("m", "n"),
    "я": ("f", "n"),
    "е": ("n", "n"),
    "го": ("m", "g"),
    "му": ("m", "d"),
    "м": ("m", "p"),
    "ю": ("f", "a"),
}

LETTERS = dict(
    a="эй", b="би", c="си", d="ди", e="и", f="эф", g="джи", h="эйч", i="ай", j="джей", k="кей",
    l="эл", m="эм", n="эн", o="оу", p="пи", q="кью", r="ар", s="эс", t="ти", u="ю", v="ви",
    w="дабл ю", x="экс", y="уай", z="зед",
)

KNOWN = dict(
    admin="админ", aga="ага", agent="эйджент", ai="эй ай", alice="элис", app="эпп",
    backend="бэкенд", blog="блог", bob="боб", bot="бот", branch="бранч", browser="браузер",
    bug="баг", build="билд", chat="чат", chrome="хром", claude="клод", client="клиент",
    code="код", commit="коммит", css="си эс эс", data="дата", deploy="деплой", dev="дев",
    director="директор", docker="докер", done="дан", duty="дьюти", editor="эдитор",
    email="имейл", error="эррор", feature="фича", file="файл", fix="фикс", frontend="фронтенд",
    git="гит", github="гитхаб", go="гоу", google="гугл", home="хоум", issue="ишью",
    java="джава", javascript="джаваскрипт", json="джейсон", kubernetes="кубернетес",
    linux="линукс", lite="лайт", login="логин", logout="логаут", main="мэйн", master="мастер",
    merge="мёрдж", mobile="мобайл", node="нод", ok="окей", online="онлайн", open="оупен",
    openai="оупен эй ай", ops="опс", page="пейдж", password="пассворд", pull="пул",
    push="пуш", python="пайтон", react="риэкт", readme="ридми", release="релиз", request="реквест",
    review="ревью", reviewer="ревьюер", rust="раст", safari="сафари", server="сервер",
    site="сайт", sqlite="эс кью лайт", studio="студио", superadmin="суперадмин", task="таск",
    tasks="таскс", test="тест", tests="тестс", token="токен", typescript="тайпскрипт",
    update="апдейт", use="юз", user="юзер", web="веб", whisper="виспер", windows="виндоус",
    writer="райтер",
)

# Как читаются сочетания букв; длинные — раньше.
SOUNDS = [
    ("tion", "шн"), ("igh", "ай"), ("sch", "ш"), ("sh", "ш"), ("ch", "ч"), ("th", "т"),
    ("ph", "ф"), ("ck", "к"), ("qu", "кв"), ("oo", "у"), ("ee", "и"), ("ea", "и"),
    ("ou", "ау"), ("ow", "оу"), ("ay", "эй"), ("ai", "эй"), ("ey", "и"), ("wh", "в"),
    ("ce", "се"), ("ci", "си"), ("cy", "си"), ("ya", "я"), ("yu", "ю"), ("yo", "йо"),
    ("a", "а"), ("b", "б"), ("c", "к"), ("d", "д"), ("e", "е"), ("f", "ф"), ("g", "г"),
    ("h", "х"), ("i", "и"), ("j", "дж"), ("k", "к"), ("l", "л"), ("m", "м"), ("n", "н"),
    ("o", "о"), ("p", "п"), ("q", "к"), ("r", "р"), ("s", "с"), ("t", "т"), ("u", "у"),
    ("v", "в"), ("w", "в"), ("x", "кс"), ("y", "и"), ("z", "з"),
]  # fmt: skip
SOUND = re.compile("|".join(pair[0] for pair in SOUNDS))


def in_words(text):
    """`text`, в котором не осталось ни цифр, ни латиницы."""
    text = re.sub(r"\b(\d{4})-(\d\d)-(\d\d)\b", r"\3.\2.\1", text)
    text = re.sub(r"\b(\d{1,2})\.(\d\d)(?:\.(\d{4}))?\b(?!\.?\d)", date, text)
    text = re.sub(r"\b(\d{1,2}):(\d\d)\b", clock, text)
    text = re.sub(r"\b(\d+)-(го|му|й|я|е|м|ю|х|ти)\b", ordinal, text)
    # Пробел между тысячами; версия и адрес — числа через точку.
    text = re.sub(r"(?<![\d.,])\d{1,3}(?:[ \u00a0\u202f]\d{3})+(?!\d)", lambda m: re.sub(r"\D", "", m[0]), text)
    text = re.sub(r"\d+(?:\.\d+){2,}", version, text)
    text = re.sub(r"([$€£₽])\s?(\d+(?:[.,]\d+)?)", r"\2\1", text)
    text = re.sub(r"(?<!\w)-(?=\d)", "минус ", text)
    text = re.sub(r"(\d+(?:[.,]\d+)?)(?:\s?([%₽$€£°]))?(?=([^\n]*))", number, text)
    text = re.sub(r"[A-Za-z]+(?:'[a-z]+)?", latin, text)
    text = re.sub("[" + re.escape("".join(SIGNS)) + "]", lambda m: f" {SIGNS[m[0]]} ", text)
    text = re.sub(r"(?<=\w)/(?=\w)", " ", text)
    return re.sub(r"[^\S\n]+", " ", re.sub(r"[^\S\n]+(?=[.,;:!?…])", "", text)).strip()


def date(found):
    day, month, year = int(found[1]), int(found[2]), found[3]
    # «2.10» — скорее версия или дробь; датой его делает год или вид «05.10».
    if not (1 <= day <= 31 and 1 <= month <= 12 and (year or len(found[1]) == 2)):
        return found[0]
    words = [num2words(day, lang="ru", to="ordinal", case="g", gender="n"), MONTHS[month - 1]]
    if year:
        words += [num2words(int(year), lang="ru", to="ordinal", case="g"), "года"]
    return " ".join(words)


def clock(found):
    hours, minutes = int(found[1]), int(found[2])
    if hours > 24 or minutes > 59:
        return f"{found[1]} {found[2]}"
    return f"{cardinal(hours)} {digits(found[2]) if minutes < 10 else cardinal(minutes)}"


def version(found):
    return " точка ".join(cardinal(int(part)) for part in found[0].split("."))


def ordinal(found):
    value, ending = int(found[1]), found[2]
    if len(found[1]) > 9:
        return digits(found[1])
    if ending not in ORDINALS:  # «3-х», «5-ти»
        return num2words(value, lang="ru", case="g")
    gender, case = ORDINALS[ending]
    return num2words(value, lang="ru", to="ordinal", gender=gender, case=case, animate=False)


def number(found):
    value, unit, after = found[1].replace(",", "."), found[2], found[3]
    if "." in value:
        words = num2words(value, lang="ru")
    # Длинное или с нулём впереди — номер, а не количество.
    elif len(value) > 9 or (value[0] == "0" and value != "0"):
        words = digits(value)
    else:
        words = cardinal(int(value), **({} if unit else agreement(value, after)))
    if unit:
        words += " " + plural(value, UNITS[unit])
    # Число бывает вплотную к букве: «25мин», «v2».
    before = found.string[: found.start()][-1:]
    return " " * before.isalpha() + words + " " * after[:1].isalpha()


def agreement(value, after):
    """Род и падеж для «1» и «2» — по тому, что считают: «одна минута», «две
    станции», «через одну неделю». У остальных чисел рода нет."""
    counted = re.match(r"\s?([а-яё]+)(?:\s([а-яё]+))?", after.lower())
    if not counted or re.search(r"1[12]$", value):
        return {}
    word, following = counted.groups()
    if value[-1] == "1":
        if re.search(r"[ую]$", word):
            return {"gender": "f", "case": "a"}
        if re.search(r"(о|е|мя)$", word):
            return {"gender": "n"}
        return {"gender": "f"} if re.search(r"[ая]$", word) else {}
    if value[-1] == "2":
        # «2 новых ошибки»: род виден у существительного.
        noun = following or word if re.search(r"[ыи]х$", word) else word
        return {"gender": "f"} if re.search(r"[ыи]$", noun) else {}
    return {}


def cardinal(value, **form):
    return num2words(value, lang="ru", **form)


def digits(value):
    return " ".join(cardinal(int(d)) for d in value)


def plural(value, forms):
    if "." in value:
        return forms[1]
    tail, last = int(value) % 100, int(value) % 10
    if last == 1 and tail != 11:
        return forms[0]
    return forms[1] if last in (2, 3, 4) and not 12 <= tail <= 14 else forms[2]


def latin(found):
    """`feature`, `API`, `useTalk` — как их произносят."""
    said = found[0].split("'")[0]
    if said.lower() in KNOWN:
        return KNOWN[said.lower()]
    return " ".join(word(part) for part in re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z]+", said))


def word(part):
    low = part.lower()
    if low in KNOWN:
        return KNOWN[low]
    if (part.isupper() and len(part) <= 5) or not re.search("[aeiouy]", low):
        return " ".join(LETTERS[c] for c in low)
    # Немое «e» на конце: `cache`, `type`.
    low = re.sub(r"(?<=[aeiouy][bcdfghklmnprstvz])e$|(?<=ch)e$", "", low)
    sounds = dict(SOUNDS)
    return SOUND.sub(lambda m: sounds[m[0]], low)
