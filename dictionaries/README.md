# Bundled dictionaries (M0 baseline)

These files are original M0 data compiled specifically for IntentShift by the
project authors. They are **not** copied from any third-party or proprietary
word list, spell-checker, neural model or dataset (no Punto, Caramba, Hunspell,
OpenCorpora or similar data is included).

## Files

- `en_common.txt` - ~5,900 common English word forms (lowercase, one per line).
  Generated offline from a hand-curated list of base lemmas (nouns, verbs,
  adjectives, function words) plus simple algorithmic English inflections
  (`s/es/ed/ing/ly/ies`). Frequency ranking proxy: function words appear first,
  followed by the remaining alphabetized forms.
- `ru_common.txt` - 8001 Russian forms generated from the project’s own stems.
- `tech_terms.txt` - brand names, product names, protocols and technical terms
  (mixed case, one per line; matched case-insensitively, including multi-word
  phrases such as `Windows Update` and `VS Code`).

The lists intentionally contain only generic everyday/common vocabulary and
public technical names. No personal data, no user text, no corpus fragments
and no copyrighted dictionary content are stored here. The generator used
simple hand-written morphological rules; occasional invalid or missing forms
are expected for an M0 statistical baseline and are documented as a known
limitation.

`Data version`: `m0-dict-2` (see `intentshift-bench` metadata).

## Воспроизводимая генерация русского словаря

Исходный генератор M0 не вошёл в репозиторий. Для `m0-dict-2` основы и
группы восстановлены по проектному `ru_common.txt` версии `m0-dict-1`.
Внешние словари для генерации не требуются. Нужен только Python 3.9+.

Правьте `scripts/ru_stems.txt`. Блоки разделяются пустой строкой.

- `[priority]` сохраняет исходный порядок частотной части списка.
- `[adjective]` содержит начальные формы. Генератор различает мягкое и
  твёрдое склонение, основы на г, к, х и шипящие, окончания -ий и -ой.
- В остальных группах в скобках перечислены окончания, ниже идут основы.
  Дефис означает нулевое окончание. При чередовании основы части парадигмы
  можно задать разными группами.
- `[fixed]` содержит отдельные формы и исключения.

Из корня репозитория выполните

```sh
python3 scripts/generate_ru.py
python3 scripts/generate_ru.py --check
python3 scripts/test_ru.py
```

CI сверяет результат побайтно и проверяет характерные формы. Тест ядра
проверяет целостность ручной замены для каждого слова. Эти проверки не
гарантируют полноты словаря или правильности всех возможных форм.
