# Построчный разбор порчи

Случай порчи означает изменение символа, уже совпадавшего с целью. Обычные пропуски в число повреждений не входят. Одна строка на сценарий, одинаковые ошибки A и H объединены. A соответствует main, H соответствует гибриду. В синтетике ID означает порядковый номер при seed 42. Во всех трёх примерах C++ латинская C (U+0043) стала кириллической С (U+0421).

Набор | ID | Метод | Ввод | Результат
---|---|---|---|---
pairs-clean | 20479 | H | `ща гляну` | `of ukzye`
pairs-clean | 20481 | H | `ща приду` | `of ghble`
new-args-clean | 34 | A+H | `cd vbh` | `св мир`
new-args-clean | 41 | H | `echo ghbdtn` | `усрщ привет`
new-args-clean | 42 | H | `printf vbh` | `зкштеа мир`
new-args-clean | 52 | H | `cd ..` | `св юю`
new-code-clean | 59 | H | `fn sum(x: i32) -> i32 { x + 1 }` | `ат ыгь(чЖ ш32) -Ю ш32 Х ч + 1 Ъ`
extra-args-clean | 11 | A+H | `basename ghbdtn` | `ифыутфьу привет`
syn-technical-all | 187 | H | `gjckt rfhn vtlktyys[ hf,jnftn C++` | `после карт медленных работает С++`
syn-technical-all | 2082 | H | `C++ gjckt gjnthz. dtlm hf,jnftn` | `С++ после потеряю ведь работает`
syn-technical-all | 2882 | H | `C++ ctujlyz cnhfybwtq ds,bhfqnt` | `С++ сегодня страницей выбирайте`

## Общие случаи v1

Ссылка ведёт на исходную строку корпуса. prefix и suffix означают ошибочную первую и вторую части, odd и even обозначают искажённые слова нечётных и чётных номеров. Позиции Unicode отсчитываются от единицы. В последнем столбце показаны только повреждённые отрезки. До преобразования в этих позициях стояли исходные символы. Изменения восстановлены по позициям CI и карте клавиш main.

Сценарий | ID | Язык | Метод | Позиции | Изменения
---|---|---|---|---|---
v1-prefix | [10604488](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L79) | ru | A+H | 6, 7, 8, 9 | `` пшёл `` → `` gi`k ``
v1-even | [10604488](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L79) | ru | A+H | 6, 7, 8, 9 | `` пшёл `` → `` gi`k ``
v1-prefix | [11241874](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L114) | ru | A+H | 50, 51, 52, 53, 54 | `` сушке `` → `` ceirt ``
v1-even | [11241874](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L114) | ru | A+H | 50, 51, 52, 53, 54 | `` сушке `` → `` ceirt ``
v1-suffix | [11069782](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L126) | ru | A+H | 28, 29, 30, 31 | `` шкаф `` → `` irfa ``
v1-odd | [11069782](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L126) | ru | A+H | 28, 29, 30, 31 | `` шкаф `` → `` irfa ``
v1-suffix | [10197772](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L613) | ru | A+H | 1, 2, 3, 5, 6, 7 | `` Кхм `` → `` R[v ``, `` кхм `` → `` r[v ``
v1-prefix | [11076682](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L668) | ru | A+H | 27, 28, 29, 31, 32 | `` баг `` → `` ,fu ``, `` ОС `` → `` JC ``
v1-odd | [11081916](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L679) | ru | A+H | 14, 15, 16 | `` рук `` → `` her ``
v1-suffix | [11585742](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L856) | ru | A+H | 36, 37, 38, 39, 40 | `` мышку `` → `` vsire ``
v1-even | [11585742](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L856) | ru | A+H | 36, 37, 38, 39, 40 | `` мышку `` → `` vsire ``
v1-suffix | [11853392](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L938) | ru | A+H | 1, 2, 3, 4, 5, 6 | `` Сундук `` → `` Ceyler ``
v1-even | [11853392](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/rus.tsv#L938) | ru | A+H | 1, 2, 3, 4, 5, 6 | `` Сундук `` → `` Ceyler ``
v1-prefix | [12340621](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L85) | en | A+H | 29, 31, 32, 33 | `` a `` → `` ф ``, `` cue `` → `` сгу ``
v1-prefix | [11455146](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L130) | en | A+H | 38, 39, 41 | `` as `` → `` фы ``, `` a `` → `` ф ``
v1-suffix | [12051040](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L232) | en | A+H | 1, 2, 3, 5, 6, 7 | `` Tom `` → `` Ещь ``, `` met `` → `` ьуе ``
v1-prefix | [10153022](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L318) | en | A+H | 27, 28, 29, 31, 32, 33 | `` Tom `` → `` Ещь ``, `` hid `` → `` ршв ``
v1-prefix | [12346921](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L325) | en | A+H | 16, 17, 19 | `` as `` → `` фы ``, `` a `` → `` ф ``
v1-odd | [12775699](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L388) | en | A+H | 15, 16, 17 | `` gun `` → `` пгт ``
v1-suffix | [12192737](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L448) | en | A+H | 1, 2, 4 | `` As `` → `` Фы ``, `` a `` → `` ф ``
v1-prefix | [10589617](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L476) | en | A+H | 23, 25, 26, 27 | `` a `` → `` ф ``, `` gay `` → `` пфн ``
v1-prefix | [11276225](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L579) | en | A+H | 43, 44, 45, 47 | `` Tom `` → `` Ещь ``, `` a `` → `` ф ``
v1-suffix | [11885104](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L693) | en | A+H | 1, 2, 3, 5, 6, 7 | `` Tom `` → `` Ещь ``, `` got `` → `` пще ``
v1-suffix | [12034352](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L721) | en | A+H | 3, 4, 5, 7 | `` got `` → `` пще ``, `` a `` → `` ф ``
v1-suffix | [12609401](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L914) | en | A+H | 6, 7, 8, 10 | `` got `` → `` пще ``, `` a `` → `` ф ``
v1-prefix | [11885676](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L980) | en | A+H | 47, 48, 50 | `` as `` → `` фы ``, `` a `` → `` ф ``
v1-prefix | [12490216](https://github.com/StanleyLl0yd/IntentShift/blob/aae642921743b4f9a99255561b8d39424968728f/benchmarks/corpus/eng.tsv#L984) | en | A+H | 26, 27, 29 | `` as `` → `` фы ``, `` a `` → `` ф ``
