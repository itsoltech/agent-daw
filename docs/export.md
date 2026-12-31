# Walidacja, master i eksport ścieżek

Polecenia korzystają z aktywnego projektu. Działają offline bez urządzenia
audio. Przy każdym eksporcie podaj **nową ścieżkę**. Program tworzy brakujące
katalogi nadrzędne, a istniejący plik lub katalog docelowy pozostawia bez zmian.

```sh
agent-daw project validate --strict --sample-rate 48000
agent-daw render Midnight.wav --sample-rate 48000 --strict
agent-daw export stems ./stems --format wav
```

`project validate` sprawdza model projektu, pliki audio, próbki, zamrożone
ścieżki, katalog wtyczek i zapisany stan urządzeń. Następnie przelicza cały
miks w pamięci, łącznie z wybrzmieniem, i sprawdza ostrzeżenia silnika.
Pozwala to wykryć również awarię urządzenia w środku utworu. Walidacja
raportuje poziom miksu. Decyzja o publikacji mastera zależy od **pomiaru
zakodowanego pliku** po konwersji częstotliwości, normalizacji i ditheringu.
Wtyczka może wygenerować inny sygnał przy kolejnym przebiegu.

Kontrola kompletności jest zawsze aktywna. Opcja `--strict` podkreśla tę
intencję w skryptach. Każdy eksport samodzielnie sprawdza źródła i swój
przebieg, więc osobna walidacja przed eksportem jest opcjonalna.

## Master

```sh
# FLAC 24-bit z metadanymi i normalizacją głośności
agent-daw render Midnight.flac --bit-depth 24 --dither tpdf \
  --normalize loudness --target-lufs -14 --true-peak-db -1 \
  --title Midnight --artist "Night Session" --track-number 1

# Przeliczenie w 96 kHz i zapis w 44,1 kHz
agent-daw render Midnight-CD.wav --sample-rate 96000 \
  --output-sample-rate 44100 --bit-depth 16 --dither tpdf

# Osiem taktów od taktu 9, z wybrzmieniem
agent-daw render Break.wav --start-bar 9 --end-bar 16 --tail \
  --normalize peak --peak-db -2
```

| Ustawienie | Działanie |
|---|---|
| `--sample-rate HZ` | Częstotliwość pracy silnika, domyślnie 48000 Hz. |
| `--output-sample-rate HZ` | Częstotliwość pliku po konwersji, domyślnie taka jak silnika. Obie wartości w zakresie 8000–384000 Hz, zależnie od obsługi przez wtyczki i kodek. |
| `--bit-depth N` | WAV stereo obsługuje 16 i 24 bity PCM oraz domyślne 32 bity float. FLAC stereo obsługuje 16 i domyślne 24 bity. |
| `--dither tpdf` lub `--dither none` | TPDF domyślnie dla PCM 16/24-bit. Dla WAV float tylko `none`. Dither jest dodawany raz przy końcowej kwantyzacji. |
| `--start BEAT --end BEAT` | Zakres w ćwierćnutach od zera, bez punktu końcowego. Można wskazać jeden koniec. Domyślnie od początku do ostatniego klipu lub markera. |
| `--start-bar N --end-bar N` | Alternatywny zakres w taktach od 1, z ostatnim taktem włącznie. Uwzględnia zmiany metrum. |
| `--tail` lub `--no-tail` | Dołącza lub pomija wybrzmienie urządzeń, maksymalnie 10 sekund. Domyślnie włączone przy braku jawnego końca. |
| `--normalize off` | Domyślnie bez zmian wzmocnienia. |
| `--normalize peak --peak-db N` | Szczyt próbkowy od −60 do 0 dBFS, domyślnie −1. Szczyt międzypróbkowy może być wyższy. |
| `--normalize loudness --target-lufs N --true-peak-db N` | Docelowa głośność od −60 do 0 LUFS, domyślnie −14. Pułap od −20 do 0 dBTP, domyślnie −1. Działa również zapis `--true-peak N`. |
| `--title`, `--artist`, `--album`, `--genre`, `--date`, `--track-number`, `--comment` | Wartości tekstowe w WAV LIST/INFO lub FLAC Vorbis Comments. |

Format mastera wynika z rozszerzenia `.wav` lub `.flac`. Tryb normalizacji
można też wybrać przez sam parametr celu. Silnik wylicza stałe wzmocnienie na
podstawie sygnału po zmianie częstotliwości. Przy normalizacji głośności
pierwszeństwo ma pułap true peak. Jeśli pułap ogranicza wzmocnienie, raport
wyjaśnia uzyskaną głośność. Uzyskanie wyższej głośności może wymagać pracy
z dynamiką w projekcie. Dla ciszy wzmocnienie pozostaje na poziomie 0 dB.

Przy eksporcie FLAC 24-bit CLI i MCP porównują rozmiar każdej ramki
z kosztem zapisania jej próbek wprost. Zbyt dużą ramkę koder zapisuje
bez predykcji. Pozostałe ramki nadal korzystają z kompresji. Na platformach
32-bitowych CLI i MCP wyłączają predykcję dla całego pliku FLAC 24-bit.
Program sprawdza długość i sumę kontrolną zdekodowanego PCM przed publikacją
pliku FLAC. Zapis przebiega ramkami, ale bufor próbek PCM nadal zajmuje
pamięć proporcjonalną do długości materiału.

**Zabezpieczenie mastera** obejmuje także miks dołączony do stemów. Próbka
o wartości bezwzględnej co najmniej 1 lub true peak powyżej 0 dBTP blokuje
publikację całego zadania z kodem 30. Program nie ścisza automatycznie
sygnału. Można poprawić poziom w projekcie, użyć jawnej normalizacji albo
zachować przekroczenia w roboczym WAV float do dalszej obróbki.

```sh
agent-daw render Premaster.wav --bit-depth 32 --allow-overs
```

`--allow-overs` wymaga miksu w formacie WAV 32-bit float. Pozostawia
aktywne kontrole kompletności i jawnie ustawiony pułap normalizacji.
Przy odsłuchu takiego pliku obniż poziom. Konwersja do PCM 16/24-bit
z sygnałem przekraczającym zakres wejściowy kończy się błędem.

## Ścieżki i magistrale

```sh
agent-daw export stems ./returns --stems buses --format flac --include-mixdown
agent-daw export stems ./parts --track @t1 --track @t3 --pre-fader \
  --start 0 --end 16 --format wav --name Midnight
```

Domyślne `--stems tracks` wybiera każdą ścieżkę audio i instrumentalną.
`--stems buses` obejmuje wszystkie magistrale oraz ścieżki kierowane
bezpośrednio na master. Przy zagnieżdżonych magistralach sprawdź routing przed
zsumowaniem stemów, bo sygnał może występować na kilku wyjściach.
Powtarzalne `--track` wybiera konkretne ścieżki lub magistrale.

Silnik rejestruje wszystkie kanały w jednym przebiegu z kompensacją opóźnień,
po insertach, domyślnie po tłumiku i panoramie. `--pre-fader` pobiera
sygnał przed tłumikiem i panoramą. Ustawienia mute i solo obowiązują.
Stemy omijają końcowy tor mastera. Indywidualne stemy WAV float zachowują
także poziomy powyżej 0 dBFS. `--include-mixdown` dodaje gotowy miks
po obróbce mastera. Domyślna nazwa bazowa to nazwa projektu.

Jeżeli system plików traktuje dwie nazwy ścieżek jako tę samą, program
dodaje do kolejnych nazw plików ` (2)`, ` (3)` itd. Dotyczy to również
różnic w wielkości liter lub zapisie znaków Unicode na części woluminów
macOS i Windows. W raporcie pozostają oryginalne nazwy ścieżek.

Opcje formatu, zakresu i normalizacji działają tak samo jak przy `render`.
Przy włączonej normalizacji wszystkie kanały otrzymują wspólne wzmocnienie
wyznaczone z miksu. Pułap true peak dotyczy wtedy miksu. Jeśli potrzebujesz
osobnego poziomu docelowego dla każdego pliku, dodaj
`--normalize-individually`. Zmieni to proporcje między ścieżkami.

## Raport i bezpieczeństwo zapisu

`--json` zwraca obiekt z wynikiem pod kluczem `data`. Pole `master`
zawiera pomiary silnika przed normalizacją i konwersją. Każdy element
`files` zawiera ścieżkę, rozmiar, liczbę ramek, zastosowane wzmocnienie
oraz pomiary odczytanego pliku, w tym `peak_db`, `true_peak_db`,
`clipped_samples`, `rms_db` i `lufs_integrated`. Dla miksu pełne pomiary
są również w `file`. Pole `notes` opisuje m.in. ograniczenia normalizacji.

| Kod | Znaczenie |
|---|---|
| 2 | Błędne argumenty, np. 32-bitowy FLAC. |
| 20 | Brak materiału, nieczytelne lub uszkodzone audio albo zmiana źródła podczas pracy. |
| 21 | Brak urządzenia, pliku wtyczki, właściwego wpisu katalogu lub procesu izolującego wtyczki. |
| 22 | Awaria lub zawieszenie wtyczki. |
| 30 | Odrzucony render, np. przekroczenie poziomu, inne ostrzeżenie silnika, niekompletny zestaw plików, błąd zapisu lub zajęta ścieżka. |

Walidacja obejmuje także pliki wyciszonych klipów i wyłączone wtyczki.
Wtyczka musi być zarejestrowana pod ścieżką zapisaną w projekcie.
Dekoder sprawdza pakiety źródłowe, długość podaną przez kontener, poprawność
próbek i dostępne sumy kontrolne. Uszkodzenia dające poprawne próbki w
formacie bez sum kontrolnych lub ucięcie na granicy pakietu bez zadeklarowanej
długości mogą pozostać niewykryte.

Pliki tymczasowe powstają obok celu. Zarezerwuj miejsce na pośrednie WAV
float dla każdego kanału stereo i na pliki wynikowe. Pojedynczy pośredni
WAV musi zmieścić się w limicie RIFF 4 GiB. Przed publikacją program sprawdza
komplet ścieżek, dekoduje wyniki, porównuje długości i synchronizuje pliki
wynikowe z dyskiem.

CLI i MCP publikują plik lub cały katalog jedną operacją zmiany nazwy
na tym samym woluminie. Linux używa `renameat2(RENAME_NOREPLACE)`, macOS
`renameatx_np(RENAME_EXCL)`, a Windows `MoveFileExW` z
`MOVEFILE_WRITE_THROUGH`. Jeśli cel powstanie w trakcie pracy lub wolumin
nie obsługuje takiej operacji, eksport kończy się błędem 30. Istniejący
cel pozostaje bez zmian, nawet gdy jest pustym katalogiem.
Wymuszone zakończenie procesu może pozostawić katalog roboczy
`.agent-daw-export-*`.

W Windows wybierz ścieżkę bez zastrzeżonych nazw urządzeń (np. `NUL.wav`
lub `COM1`), końcowych kropek i spacji oraz nazw alternatywnych strumieni
danych. Jeżeli nazwa bazowa stemów z projektu lub `--name` jest nazwą
urządzenia, program poprzedzi ją znakiem `_`.

## Testy

```sh
cargo test --locked --lib export::
cargo test --locked --test humanize cli_and_mcp_publish_complete_exports_and_refuse_reuse
```

Dodatkowy test linuksowy uruchamia wtyczkę testową Cadenzy.
Automatyka wywołuje awarię CLAP w połowie klipu. Test sprawdza kod 22 przy
walidacji, renderze i eksporcie stemów oraz zachowanie wcześniejszego pliku.
Wtyczka testowa znajduje się w tym samym obszarze roboczym Cargo.

```sh
cargo build --locked
cargo build --locked \
  --target-dir "$PWD/target/export-fixture" -p cadenza-test-plugins --example clap_crash
AGENT_DAW_BIN=target/debug/agent-daw \
AGENT_DAW_CRASH_CLAP=target/export-fixture/debug/examples/libclap_crash.so \
  cargo test --locked --lib export::tests::real_clap_crash_mid_render -- --ignored
```
