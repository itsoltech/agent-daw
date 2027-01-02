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

Wbudowane instrumenty to `poly_synth`, `hybrid_synth`, `instrument_rack`,
`drum_designer`, `drum_machine`, `electric_piano`, `sampler` i `drum_sampler`.
Efekty to `gain`, `eq`, `compressor`, `volume_shaper`, `limiter`, `vintage`,
`reverb`, `studio_room`, `delay`, `chorus`, `saturator`, `pitch_correct`, `transient_shaper`,
`rate_reducer`, `amp_cab`, `multiband_saturator`, `resonant_saturator`, `guitar_amp` i `wah`. Dodaj przed nazwą
`builtin:`. Lista fabrycznych ustawień jest dostępna przez `inspect --presets`.

## Poly Synth i arpeggiator

W **F6 → Devices → Instruments** wybierz **Poly Synth**. Menu **Preset**
zawiera 250 brzmień w 12 kategoriach. W **Bass** spróbuj **Anchor Sub**,
w **Lead** wybierz **Skyline Supersaw**, a w **Pad** posłuchaj **Horizon Pad**.
Wczytanie brzmienia przywraca również jego modulatory.

W edytorze MIDI (**F7**) przycisk **Arp** otwiera arpeggiator całej ścieżki.
Zaznacz **Enable** albo wybierz gotowy wzór, np. **Cascade**. W klipie
pozostaje akord. Do instrumentu trafiają kolejne dźwięki z tego akordu.
Kategoria brzmień **Arp** pozwala dobrać barwę do takiej partii.

W [ćwiczeniu z muzyki elektronicznej](electronic.md) znajdziesz ustawienia
oscylatorów, pięciu trybów filtra i obwiedni. Dowiesz się też, jak
[wczytać własną tablicę z WAV](electronic.md#własna-tablica-z-wav),
[narysować LFO](electronic.md#rysowane-lfo)
i [zapisać arpeggio do WAV](electronic.md#resampling-i-eksport).

## Dynamika podczas odtwarzania

Zaznacz ścieżkę instrumentalną. W inspektorze lub po kliknięciu prawym
przyciskiem nagłówka ścieżki ustaw **Velocity variation** na 25%.
Porównaj kilka powtórzeń akordu z ustawieniem 0%. Na zamrożonej ścieżce
najpierw cofnij zamrożenie.

Suwak zmienia siłę uderzeń wysyłaną do instrumentu w czasie odtwarzania
i renderowania. Działa na wszystkie klipy ścieżki. Nuty, ich pozycje
i wartości velocity w eksporcie MIDI pozostają bez zmian.

- Zakres to całkowite wartości 0–100%. Domyślne 0% wyłącza efekt. Przy
  100% odchylenie wynosi do 10 jednostek velocity MIDI w każdą stronę.
  Ciche nuty zmieniają się mniej. Głosy akordu zachowują wspólny akcent
  z drobnymi różnicami między dźwiękami. Przy powtórzeniu tej samej pętli
  usłyszysz ten sam układ akcentów.
- We wbudowanych zestawach perkusyjnych stopa GM 35/36 zachowuje swoją
  siłę. Na zwykłej ścieżce basowej te same numery oznaczają dźwięki basu
  i podlegają zmianom.
- Przy włączonym **Arp** suwak działa na każdy wygenerowany krok, również
  podczas gry na żywo. Bezpośrednie wejście MIDI bez arpeggiatora zachowuje
  siłę, z jaką zagrasz na klawiaturze.

W CLI użyj pierwszego polecenia. Drugie pokazuje tę samą zmianę przez
narzędzie MCP `update_track` z polami `track_id` i `velocity_variation`.

```sh
agent-daw track update @t1 --velocity-variation 25
agent-daw tool update_track '{"track_id":"@t1","velocity_variation":25}'
```

W samplerze zmiana velocity przy progu dynamiki może uruchomić inne
nagranie. Aby zachować warstwę, zostaw **Velocity variation** na 0%
i użyj [Variation w samplerze](#ustawienia-samplera). W [Poly Synth](electronic.md#głosy-obraz-stereo-i-filtr)
**Variation** różnicuje siłę, barwę, atak i wybrzmienie kolejnych dźwięków
wewnątrz instrumentu. Jeśli chcesz też przesunąć wejścia lub zmienić tylko
fragment klipu, zaznacz nuty w piano roll i wybierz [Humanize](humanize.md).

## Instrumenty akustyczne

W przeglądarce (**F6**) wybierz **Devices → Acoustic**. Znajdziesz tu 34 brzmienia
pogrupowane według rodzin instrumentów. Kolejnych sześć znajdziesz w sekcji
[Guitar](#gitary-i-efekty-gitarowe). Możesz szukać po polsku, np. `skrzypce solowe`,
`saksofon tenorowy` lub `puzon`.

Przeciągnij instrument pod ostatnią ścieżkę, aby utworzyć nową.
Podwójne kliknięcie zastępuje instrument na zaznaczonej ścieżce
instrumentalnej. Jeśli to Sampler, możesz też zmienić brzmienie w jego menu
**Preset → Acoustic**. Zmianę cofniesz przez **Ctrl+Z** (na macOS **⌘Z**).

Żeby porównać brzmienia bez zmiany ścieżki, zatrzymaj odtwarzanie, zaznacz
sampler i kliknij trójkąt obok nazwy na liście **Presets**. Każda fraza
mieści się w rejestrze nagranego instrumentu. Na fortepianie usłyszysz
różne siły uderzenia, a na kotłach także naprzemienne wykonania.

Sampler dobiera najbliższe nagranie i zmienia jego wysokość. Możesz zagrać
na całej klawiaturze, ale barwa będzie najbardziej naturalna w podanym
zakresie (C4 = 60). Tabela podaje rzeczywistą wysokość dźwięku.

| Instrument | Nazwa ustawienia w programie i CLI | Zakres nagrań MIDI |
|---|---|---|
| Fortepian koncertowy | Grand Piano | 21–105 |
| Pianino | Upright Piano | 24–103 |
| Organy piszczałkowe | Pipe Organ | 36–96 |
| Skrzypce solo | Solo Violin | 55–93 |
| Sekcja skrzypiec | Chamber Violins | 55–86 |
| Sekcja altówek | Chamber Violas | 48–86 |
| Sekcja wiolonczel | Chamber Cellos | 36–77 |
| Kontrabas grany smyczkiem | Bowed Bass | 28–59 |
| Skrzypce staccato | Staccato Violins | 55–86 |
| Wiolonczele staccato | Staccato Cellos | 36–74 |
| Skrzypce pizzicato | Pizzicato Violins | 55–86 |
| Wiolonczele pizzicato | Pizzicato Cellos | 36–74 |
| Kontrabas pizzicato | Pizzicato Bass | 28–59 |
| Flet piccolo | Piccolo | 79–103 |
| Flet poprzeczny | Concert Flute | 60–93 |
| Obój | Oboe | 58–89 |
| Klarnet | Clarinet | 50–82 |
| Fagot | Bassoon | 34–75 |
| Saksofon altowy | Alto Sax | 49–80 |
| Saksofon tenorowy | Tenor Sax | 44–82 |
| Waltornia | French Horn | 36–77 |
| Trąbka | Solo Trumpet | 57–84 |
| Puzon tenorowy | Tenor Trombone | 34–65 |
| Tuba | Tuba | 29–62 |
| Waltornia staccato | Staccato Horn | 33–77 |
| Trąbka staccato | Staccato Trumpet | 53–84 |
| Kotły | Timpani | 42–54 |
| Marimba | Marimba | 41–96 |
| Ksylofon | Xylophone | 67–108 |
| Dzwonki orkiestrowe | Glockenspiel | 79–108 |
| Harfa | Concert Harp | 28–101 |
| Strumstick | Strumstick | 50–81 |
| Cytra wietnamska (đàn tranh) | Dan Tranh | 47–80 |
| Psałterium szarpane | Plucked Psaltery | 70–90 |

### Jak dobrać artykulację

Zaznacz ścieżkę instrumentalną i naciśnij **F7**, aby otworzyć piano roll.
Na pustej ścieżce program utworzy jednotaktowy klip. Ponowne **F7** na tej
samej ścieżce zamyka edytor. Klawiszem **P** wybierz rysowanie i klikaj
w siatkę. Przytrzymaj **Alt** i obracaj kółkiem myszy nad nutą, żeby zmienić
jej velocity. Edytor pokazuje wartość w procentach.

- **Długie nuty** zagrasz na organach, skrzypcach solo, sekcjach **Chamber**,
  kontrabasie **Bowed Bass** i dętych bez oznaczenia **Staccato**. Przytrzymaj
  klawisz lub pedał. Wybierz [Humanize](humanize.md#profile) obok **Quantize**.
  Na dętych wariant A zaczyna od profilu **Winds**, a na skrzypcach solo
  i w sekcjach **Chamber** od **Bowing**. Porównaj **Expression** 0% i 40%
  na jednej długiej nucie. Żeby zmienić dynamikę całej linii, wypróbuj
  [Phrasing](humanize.md#puls-fraza-i-ekspresja).
- **Krótkie akcenty** zagraj na osobnej ścieżce. Wybierz **Staccato Violins**
  lub **Staccato Cellos** do rytmicznych smyczków, a **Staccato Horn** lub
  **Staccato Trumpet** do akcentów blachy.
- **Szarpane struny** wybrzmią dłużej, jeśli wydłużysz nuty w edytorze MIDI.
  Na harfie i cytrze spróbuj lekko przesunąć w czasie kolejne nuty akordu.
- **Fortepian** reaguje na siłę uderzenia. W **Grand Piano** wartości MIDI
  1–54 wybierają delikatne uderzenie, 55–94 średnie, a 95–127 mocne.
  **Upright Piano** przełącza się na mocniejsze nagranie przy 80.
- **Kotły** mają dwie warstwy dynamiki, każda z dwoma wykonaniami. Próg
  wynosi 80 w skali MIDI. Zagraj serię krótkich nut MIDI 46 z velocity 50%,
  a ostatnią zaakcentuj przy 80%.
- **Marimba** zaczyna w **Humanize** od profilu **Percussion**. Na powtarzanych
  ósemkach posłuchaj, jak po mocnym uderzeniu pałeczki pojawia się krótsza,
  cichsza odpowiedź. Dla porównania wybierz dla B profil **Keys**.

W otwartym projekcie możesz rozdzielić długie i krótkie nuty wiolonczel na dwie ścieżki.

```sh
agent-daw inspect builtin:sampler --presets
agent-daw track add Wiolonczele --instrument builtin:sampler --preset "Chamber Cellos"
agent-daw track add Akcenty --instrument builtin:sampler --preset "Staccato Cellos"
```

### Ustawienia samplera

Kliknij dwukrotnie nazwę instrumentu w nagłówku ścieżki. W sekcji
**GLOBAL · ALL ZONES** kliknij wartość, żeby ją wpisać, lub przeciągnij
ją w pionie. Oba ustawienia działają podczas odtwarzania i pozostawiają
nuty MIDI bez zmian.

- **Variation** (0–100%) różnicuje siłę, atak, wybrzmienie, barwę i strój
  kolejnych dźwięków. Zmiany są powtarzalne. Zachowują czas uderzenia
  i wybór warstwy velocity.
- **Vibrato** (0–40 centów) dodaje po ataku stopniowo narastające wibrato,
  niezależne dla każdego głosu. Sumuje się z efektem kółka modulacji.
  Na nagraniach z naturalnym wibratem zacznij od kilku centów.

W 13 brzmieniach sampler odtwarza kolejno różne nagrania tej samej nuty
(*round robin*), nawet gdy ustawisz **Variation** na 0%.

| Liczba wykonań | Brzmienia |
|---|---|
| 4 | Electric Guitar, Electric Bass, Picked Bass |
| 2 | Archtop Guitar, Muted Guitar, Staccato Violins, Staccato Cellos, Staccato Horn, Staccato Trumpet, Pizzicato Violins, Pizzicato Cellos, Pizzicato Bass, Timpani |

W **Muted Guitar** drugie uderzenie pochodzi z nagrania tej samej struny
na tym samym progu przy innej sile szarpnięcia. Po wyrównaniu głośności
i barwy część wysokich dźwięków nadal wybrzmiewa krócej.

Dla własnych próbek kliknij strefę prawym przyciskiem i wybierz
**Round-robin group**. Przypisz wykonania tej samej nuty do wspólnej grupy
(1–128). Przy każdym uderzeniu zagra jedna pasująca strefa z każdej grupy.
Przy **Off** (0) pasujące strefy grają równocześnie.
Jeśli w otwartym projekcie zabraknie jednego z nagrań, sampler pomija
je w cyklu. Eksport w trybie `--strict` nadal wymaga kompletu plików.

## Gitary i efekty gitarowe

W **F6 → Devices → Guitar** znajdziesz sześć brzmień. Możesz też wybrać
**Preset → Guitar** w samplerze. Wyszukiwarka rozpoznaje m.in. „gitara klasyczna”,
„gitara tłumiona” i „bas kostką”.

| Instrument | Nazwa ustawienia w programie i CLI | Zakres nagrań MIDI |
|---|---|---|
| Gitara klasyczna z nylonowymi strunami | Nylon Guitar | 38–81 |
| Gitara archtop nagrana mikrofonem | Archtop Guitar | 37–84 |
| Gitara elektryczna nagrana bez wzmacniacza | Electric Guitar | 36–85 |
| Gitara elektryczna tłumiona dłonią | Muted Guitar | 40–86 |
| Bas grany palcami | Electric Bass | 28–73 |
| Bas grany kostką | Picked Bass | 25–73 |

Narysuj kilka akordów tak, żeby nuty każdego akordu zaczynały się razem.
W **Humanize** wariant A dla gitary użyje profilu **Strumming**.
Ustaw **Strum** na 15 ms, a potem na 32 ms i porównaj ataki akordów.
Na basie elektrycznym wariant A zaczyna od profilu **Bass**.

Z **Devices → Effects** przeciągnij efekty na ścieżkę instrumentu lub własnego
nagrania. Kolejność w tabeli odpowiada kolejności przetwarzania sygnału.

| Brzmienie | Efekty i ustawienia |
|---|---|
| Delikatne arpeggia | Compressor — Guitar Picking → Reverb — Guitar Room |
| Funk | Wah — Funk Envelope → Guitar Amp — Clean Combo → Chorus — Vintage Guitar Chorus |
| Rockowy riff | Guitar Amp — British Crunch lub Tight Stack |
| Solo | Guitar Amp — Singing Lead → Delay — Guitar Rhythmic Echoes → Reverb — Guitar Lead Hall |
| Bas z lekkim przesterem | Guitar Amp — Bass Parallel |

W **Guitar Amp** przeciągnij punkt poziomo, żeby zwiększyć przester (**Drive**),
lub pionowo, żeby zmienić charakter kolumny (**Cabinet**). Pokrętłem **Master**
wyrównaj głośność. W **Wah** wybierz **Manual**, aby sterować pedałem przez
automatyzację **Position**, **Envelope**, aby reagował na siłę uderzenia,
lub **LFO**, aby poruszał się w stałym tempie.

Poniższy przykład zakłada pusty projekt. Gitara otrzyma identyfikator
`@i1`, a saksofon `@i2`.

```sh
agent-daw track add Gitara --instrument builtin:sampler --preset "Electric Guitar"
agent-daw fx set @i1 variation 30
agent-daw fx add @t1 builtin:wah --preset "Funk Envelope"
agent-daw fx add @t1 builtin:guitar_amp --preset "Clean Combo"
agent-daw track add Saksofon --instrument builtin:sampler --preset "Tenor Sax"
agent-daw fx set @i2 vibrato 8
```

### Nagrania i przenoszenie projektu

Na 40 brzmień samplera składa się 838 nagrań FLAC (74 856 029 bajtów,
około 75 MB), w tym 213 dodatkowych wykonań do powtarzanych nut.
Zestawy perkusyjne korzystają z kolejnych 256 plików. Wszystkie nagrania
są w repozytorium i paczkach programu. Przy pierwszym użyciu samplera
program kopiuje je do wspólnego katalogu próbek fabrycznych na dysku.
Działają offline we wszystkich projektach.

Starsze projekty zachowują zapisane strefy. Jeśli w projekcie brakuje
parametrów **Variation** i **Vibrato**, oba mają wartość 0. Żeby wczytać
dodatkowe wykonania, wybierz ponownie brzmienie fabryczne w menu **Preset**.
Zastąpi to dotychczasowe strefy, parametry i modulatory samplera.
Starsze wersje programu obsługują tylko grupy round robin od 1 do 16.

Jeśli chcesz dołączyć do projektu kopie użytych próbek fabrycznych, zapisz projekt,
wykonaj `agent-daw project collect --factory` i ponownie zapisz projekt.
Następnie [przenieś cały katalog projektu](platforms.md#przenoszenie-utworu).
Gdy udostępniasz próbki, dołącz [informacje o autorach, licencjach i zmianach
w nagraniach](../assets/samples/CREDITS.md). Dotyczy to zwłaszcza próbek
[Grand Piano](../assets/samples/CREDITS.md#grand-piano) Alexandra Holma
(CC BY 3.0) oraz [Muted Guitar](../assets/samples/CREDITS.md#saxophones-and-guitars)
Geoffreya Waggotta (CC BY 4.0). Geoffrey Waggott zwolnił gotowe utwory
z obowiązku podawania jego autorstwa.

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

## Stopa na wejściu sterującym

Umieść efekt na ścieżce basu. Jako źródło sterujące wskaż osobną ścieżkę
stopy. W przykładzie `@t1` to stopa, `@t2` to bas, a `@f1` to nowy kompresor.
Podstaw identyfikatory ze swojego projektu.

```sh
agent-daw fx add @t2 builtin:compressor
agent-daw fx sidechain @f1 @t1 --pre
agent-daw fx set @f1 threshold -22dB
agent-daw fx set @f1 ratio 4
agent-daw fx set @f1 attack 2ms
agent-daw fx set @f1 release 120ms
```

W edytorze kompresora kliknij pole **Key · Own input** i wybierz ścieżkę stopy.
Po podłączeniu jej nazwa pojawi się obok **Key from**. **Listen to key**
pozwala sprawdzić, co dociera do detektora. Jeśli na tej samej ścieżce
grają też talerze, spróbuj `agent-daw fx set @f1 key_lp 160Hz`.
Filtr działa tylko na sygnał sterujący. Wyłącz odsłuch wejścia, dostrój
**Threshold** do 3–6 dB redukcji na uderzeniu, a potem ustaw **Release**
tak, żeby bas wracał przed kolejną nutą.

| Cel | Efekt |
|---|---|
| Mocniejsze uderzenia mają głębiej ściszać bas | **Compressor** z wejściem sterującym |
| Każde wykryte uderzenie ma wyzwalać tę samą krzywą | **Volume Shaper → Sidechain**, np. **Kick Lock** |
| Głośność ma pulsować także w przerwie perkusji | **Volume Shaper → Beat**, np. **Sub Pocket** albo **Offbeat Bloom** |

W **Volume Shaper** krzywą narysujesz na wykresie **Volume curve**.
W trybie **Sidechain** wybierz **Key source**. Bez źródła efekt przepuszcza
dźwięk bez zmian. W trybie **Beat** wybierz odstęp w **Sync**.
[Przykład z przesuniętą stopą](electronic.md#volume-shaper-i-stopa)
pokazuje różnicę między tymi trybami.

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
