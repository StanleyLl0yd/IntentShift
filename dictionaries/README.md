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
- `ru_common.txt` - ~8,200 common Russian word forms (lowercase, one per line).
  Generated offline from hand-curated regular nouns, adjectives, verbs and
  function words plus simple declension/conjugation rules. A small set of
  irregular verbs is included explicitly. Frequency ranking proxy: function
  words appear first, followed by the remaining alphabetized forms.
- `tech_terms.txt` - brand names, product names, protocols and technical terms
  (mixed case, one per line; matched case-insensitively, including multi-word
  phrases such as `Windows Update` and `VS Code`).

The lists intentionally contain only generic everyday/common vocabulary and
public technical names. No personal data, no user text, no corpus fragments
and no copyrighted dictionary content are stored here. The generator used
simple hand-written morphological rules; occasional invalid or missing forms
are expected for an M0 statistical baseline and are documented as a known
limitation.

`Data version`: `m0-dict-1` (see `intentshift-bench` metadata).
