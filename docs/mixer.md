# Mikser, instrumenty, wtyczki i automatyka

## Pierwszy miks z wbudowanymi urządzeniami

W nowym projekcie utwórz partię basu, wyślij jej kopię do pogłosu i dodaj
kompresor na sumie. Przykład działa bez instalacji CLAP i VST3.

```sh
agent-daw project new Szkic --tempo 124
agent-daw track add Bas --instrument builtin:poly_synth --preset "Sub Bass"
agent-daw midi clip add @t1 --start 0 --length 4
agent-daw midi notes add @c1 --note 36,0,1,100 --note 43,2,1,96
agent-daw track add Pogłos --type bus
agent-daw fx add @b1 builtin:reverb --preset "Large Hall"
agent-daw fx set @f1 mix 100 --unit %
agent-daw mix gain @t1 -6dB
agent-daw mix pan @t1 -0.25
agent-daw mix send @t1 @b1 -16dB
agent-daw fx add master builtin:compressor
agent-daw inspect @f2 --params --query threshold
agent-daw fx set @f2 @param1 -18 --unit dB
agent-daw snapshot --compact
```

W kolejnych przykładach podstaw identyfikatory ze swojej sesji. Z opcją
`--json` po utworzeniu ścieżki odczytaj `data.track` i, jeśli ma instrument,
`data.device`. Po wstawieniu efektu odczytaj `data.device`. Po zmianie kolejności
ścieżek lub efektów te identyfikatory dalej oznaczają te same obiekty.
Po otwarciu innego projektu ponownie sprawdź identyfikatory.

## Katalog CLAP, VST3 i urządzeń wbudowanych

```sh
agent-daw plugin scan
agent-daw plugin scan --path "$HOME/.clap" --path "$HOME/.vst3"
agent-daw plugin scan --path ./wtyczki --format vst3
agent-daw plugin list --format clap --query "Surge XT" --role instrument --json
agent-daw plugin list --format vst3 --query "Compressor Stereo" --role effect
agent-daw plugin list --format builtin --limit 5 --offset 0
agent-daw inspect @d1 --params --query filter --limit 10
agent-daw inspect builtin:poly_synth --presets
```

Bez `--path` skaner używa katalogów systemowych oraz `CLAP_PATH` i `VST3_PATH`.
Każde `--path` wskazuje katalog, plik lub pakiet wtyczki. Podane ścieżki
zastępują standardowe miejsca wyszukiwania w tym przebiegu. Skanowanie
uruchamia oddzielny proces dla każdego nowego lub zmienionego pliku.
Awarię, nieprawidłowy plik albo przekroczenie limitu 20 sekund widać
w `data.blocked` wraz z przyczyną. Skaner pomija zablokowany plik do czasu
jego zmiany. Uruchamiaj tylko zaufane wtyczki, ponieważ proces potomny
ma uprawnienia użytkownika. Sam skan zmienia katalog, nie rewizję utworu.

`plugin list` obsługuje formaty `all` (domyślny), `builtin`, `clap`, `vst3`.
Filtr `--query` szuka wszystkich słów bez rozróżniania wielkości liter
w nazwie, identyfikatorze, opisie i danych producenta. Dokładna nazwa trafia
na początek wyników. `data.devices` zawiera `id` (np. `@d1`), `name`, `role`,
`format` i `key`. Pełny klucz, np. `clap:org.surge-synth-team.surge-xt`,
można podać zamiast `@d1`. Skanowanie działa przed otwarciem projektu.
Krótkie identyfikatory katalogowe pobieraj w aktywnej sesji.

Wbudowane instrumenty to `poly_synth`, `drum_machine`, `electric_piano`,
`sampler` i `drum_sampler`. Efekty to `gain`, `eq`, `compressor`, `limiter`,
`reverb`, `delay`, `chorus`, `saturator` i `pitch_correct`. Dodaj przed nazwą
`builtin:`. Lista fabrycznych ustawień jest dostępna przez `inspect --presets`.

## Ścieżki i grupy

```sh
agent-daw track add Wokal --type audio --color '#88ccdd'
agent-daw track add Klawisze --type midi --output @b1
agent-daw track add Syntezator --instrument @d1
agent-daw track add Sekcja --type folder
agent-daw track update @t2 --name "Wokal główny" --folder @t5
agent-daw track update @t2 --folder none --color none
agent-daw track update @t3 --instrument builtin:electric_piano --preset "Classic Tine"
agent-daw track reorder @t3 0
agent-daw track delete @t5
```

Domyślny typ ścieżki to `audio`. Opcja `--instrument` wybiera typ `midi`
(również `instrument`), a samo `--type midi` ładuje `builtin:poly_synth`.
`--output` przyjmuje magistralę lub `master`. Typ `folder` pozwala wspólnie
regulować poziom, wyciszenie i solo ścieżek wewnątrz folderu. Do przetwarzania
wspólnego sygnału służy `bus`. Pozycje w `reorder` są liczone od zera.
Można też podać `--index 0`.

Zastąpienie instrumentu usuwa jego poprzednią automatykę. Usunięcie
ścieżki usuwa jej klipy i automatykę. Usunięcie magistrali odłącza wysyłki
i kieruje sygnały, które na nią trafiały, na sumę. Zmianę cofniesz przez
`agent-daw undo`.

## Korekcja wokalu w czasie rzeczywistym

Wybierz niezamrożoną ścieżkę audio z pojedynczym głosem. W tym przykładzie
`@t1` to wokal w tonacji a-moll, a `@f1` to identyfikator efektu z pierwszego
polecenia. W trybie `--json` znajdziesz go w polu `data.device`.

```sh
agent-daw vocal tune @t1 --style "Modern Pop" --key A --scale minor --live on
agent-daw vocal tune @t1 --tolerance 12 --formant -2
agent-daw inspect @f1 --params --all
agent-daw vocal tune @t1 --live off
```

`vocal tune` wstawia `builtin:pitch_correct` na początku łańcucha efektów.
Jeśli efekt już jest na ścieżce, polecenie edytuje pierwszą jego instancję
w dotychczasowym miejscu. Zachowuje automatykę, wejście MIDI i stan bypass.
Jeśli efekt był wyłączony, włącz go przez `agent-daw fx bypass @f1 off`.
Jedno `agent-daw undo` cofa całą zmianę.

Nowy efekt domyślnie używa stylu `Natural` i skali chromatycznej.
Do wyboru są też `Modern Pop`, `Trap Tune`, `Hard Tune` i `Gentle`.
Styl ustawia czas reakcji (`--retune`, 0–400 ms), siłę korekcji
(`--amount`, 0–100%), zachowanie naturalnych wahań na długich nutach
(`--humanize`, 0–100%) oraz tolerancję odchylenia od celu
(`--tolerance`, 0–50 centów). Wartości podane ręcznie mają pierwszeństwo.
Przy kolejnych wywołaniach bez `--style` zmieniają się tylko wskazane parametry.

- `--key` przyjmuje nazwę dźwięku bez oktawy, np. `A`, `F#` lub `Bb`.
  Skale `--scale` to `chromatic`, `major`, `minor`, `"harmonic minor"`,
  `"melodic minor"`, `dorian`, `phrygian`, `lydian`, `mixolydian`,
  `"major pentatonic"`, `"minor pentatonic"` i `blues`.
- `--formant` przesuwa formanty od −4 do +4 półtonów bez zmiany wysokości
  nuty. Ujemne wartości przyciemniają głos, a dodatnie go rozjaśniają.
- `--live on` zmniejsza opóźnienie efektu podczas odsłuchu. Wybierz ten tryb
  przed nagrywaniem. Do miksu i niższych głosów użyj `--live off` (Studio).
  Tryb Live zmienia opóźnienie, więc jest dostępny w `inspect --params --all`
  i nie podlega automatyce.

W MCP podaj te same argumenty w `daw_command`. Nazwa stylu zajmuje jeden
element tablicy, np. `{"argv":["vocal","tune","@t1","--style","Modern Pop","--key","A","--scale","minor"]}`.

## Łańcuch efektów i parametry

```sh
agent-daw fx add @t2 @d2 --index 0
agent-daw inspect @f3 --params "Attack threshold"
agent-daw fx set @f3 "Attack threshold" -18 --unit dB
agent-daw inspect @i1 --params --query gain --limit 10 --offset 0
agent-daw fx set @i1 gain -3dB
agent-daw fx reset @i1 gain
agent-daw fx bypass @f3 on
agent-daw fx bypass @f3 off
agent-daw fx reorder @f3 0
agent-daw fx sidechain @f2 @t1 --pre
agent-daw fx sidechain @f2 none
agent-daw fx capture @f3
agent-daw fx remove @f3
```

`@d2` w tym przykładzie oznacza LSP Compressor Stereo VST3. `@i1` wskazuje
wbudowany syntezator z pierwszego przykładu. `fx add` bez `--index` dodaje
efekt na końcu łańcucha. `fx sidechain` kieruje sygnał innej ścieżki na wejście
sterujące obsługiwanego efektu. `--pre` pobiera sygnał sprzed tłumika.
`fx capture` zapisuje stan pojedynczej wtyczki zewnętrznej w projekcie.
`fx remove` działa też na instrumentach. Ścieżka pozostaje wtedy bez instrumentu.

`inspect` rozpoznaje urządzenie w katalogu (`@d`), instrument (`@i`) i efekt
(`@f`). `--params` zwraca parametry dostępne dla automatyki. Dodaj `--all`,
aby uwzględnić również pozostałe edytowalne parametry. Użyj jednego filtra
w postaci `--params "tekst"`, `--query "tekst"` lub `--filter "tekst"`.
Dla parametrów i listy urządzeń `--offset` zaczyna się od zera, `--limit`
wynosi domyślnie 50 i przyjmuje wartości 1–500. `data.next_offset` wskazuje
kolejną stronę lub ma wartość `null`.

W `data.params` pole `id` (np. `@param1`) identyfikuje parametr danego typu
urządzenia niezależnie od strony wyników. `fx set`, `fx reset` i automatyka
przyjmują również `key`, dokładną nazwę albo dla wtyczek `moduł/nazwa`.
Przy niejednoznacznych nazwach użyj klucza. `value` oznacza ustawioną
wartość statyczną lub domyślną. Gdy wartość jest zapisana wyłącznie w stanie
binarnym wtyczki, pole ma wartość `null`. `fx reset` usuwa jawne ustawienie.

### Jednostki

- Bez jednostki lub z `--unit plain` podawaj liczbę w skali `min`–`max`
  z `inspect`. Przełączniki z `stepped=true` wymagają liczb całkowitych.
- Wbudowane urządzenia opisują jednostki w `unit`. Można używać przyrostków
  takich jak `-6dB`, `10ms`, `0.4s`, `2kHz` lub osobnej opcji `--unit`.
  Dla parametrów w hercach działa przeliczenie z kHz, a w czasie między s i ms.
- Katalog Cadenzy nie udostępnia ogólnych jednostek CLAP ani VST3. Dla
  rozpoznanych parametrów LSP VST3 interfejs korzysta z identyfikatorów portów
  i [metadanych kompresora](https://github.com/lsp-plugins/lsp-plugins-compressor/blob/master/src/main/meta/compressor.cpp).
  Przy `unit=amplitude` opcja `--unit dB` przelicza poziom wzorem
  `10^(dB/20)`. Dla `Output gain` w LSP Delay Compensator Stereo ustawienie
  `-6.0206dB` daje około `0.5`. Odczyt JSON zawiera również `value_db`.
  Przy nieznanej jednostce interfejs pokazuje `plain` i odrzuca przeliczenie z dB.

## Poziomy, panorama i wysyłki

```sh
agent-daw mix gain @b1 -12dB
agent-daw mix gain master -3dB
agent-daw mix pan master 0
agent-daw mix mute @t2 on
agent-daw mix mute @t2 off
agent-daw mix solo @t1 on
agent-daw mix solo @t1 off
agent-daw mix route @t2 @b1
agent-daw mix route @t2 master
agent-daw mix send @t2 @b1 -18dB --pre
agent-daw mix send @t2 @b1 -14dB --post
agent-daw mix send @t2 @b1 off
```

`gain` i `send` przyjmują poziomy od −144 do +12 dB. `pan` przyjmuje od −1
(lewo) do +1 (prawo). Dla `mute`, `solo` i `bypass` pominięcie wartości
oznacza `on`. Wyjście `route` prowadzi cały sygnał do magistrali lub na sumę.
Wysyłka `send` tworzy dodatkową drogę, domyślnie za tłumikiem. Kolejne
ustawienie dla tej samej pary ścieżka–magistrala aktualizuje istniejącą
wysyłkę, zachowując jej automatykę i dotychczasowe miejsce pobierania
sygnału, chyba że podasz `--pre` lub `--post`. Pętle połączeń są odrzucane.

Suma (`master` lub `@master`) obsługuje poziom, panoramę, efekty i automatykę.
Nie ma wysyłek ani solo, a wyjście prowadzi do sprzętu. Silnik ignoruje flagę
wyciszenia sumy, więc `mix mute master` zgłasza błąd. Wycisz wybrane ścieżki
lub magistrale. Ustawienie poziomu sumy na −144 dB zadziała tylko wtedy,
gdy jej automatyka nie nadpisuje tłumika.

## Automatyka

```sh
agent-daw automation set @t1 volume --point 0,-6 --point 16,-3 --point 32,-5 --unit dB
agent-daw automation set @t1 pan --point 0,-0.5,smooth --point 4,0.5
agent-daw automation set @t1 send:@b1 --point 0,-24 --point 8,-12
agent-daw automation set @f1 decay --point 0,1.5 --point 8,3 --unit s
agent-daw automation set master volume --point 0,0,linear,0.3 --point 32,-12
agent-daw automation clear master volume
```

`set` zastępuje całą obwiednię. Każdy punkt ma postać
`ćwierćnuta,wartość[,kształt[,napięcie]]`. Pozycje są liczone od zera
i zaokrąglane do 1/960 ćwierćnuty. Dwa punkty w tej samej pozycji po
zaokrągleniu powodują błąd. Kształt odcinka do następnego punktu to
`linear` (domyślny), `hold`, `smooth`, `double_curve` lub `stairs`.
Napięcie mieści się w przedziale od −1 do 1. Wysyłkę można też wskazać przez
jej `@s1` z `data.send`. Te same jednostki obowiązują w `fx set` i w punktach
automatyki. Silnik interpoluje przeliczone wartości w skali parametru.
