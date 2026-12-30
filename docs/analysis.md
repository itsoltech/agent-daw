# Analiza miksu i mastering

Zacznij od projektu zawierającego audio lub MIDI z instrumentem. Pomiar
obejmuje cały utwór razem z wybrzmieniem efektów. Użyj częstotliwości
próbkowania z docelowego eksportu. Domyślna wartość wynosi 48 000 Hz.

## Od pomiaru do korekty

```sh
agent-daw snapshot --compact
agent-daw analyze mix --cache --sample-rate 48000
agent-daw analyze track @t4 --from @r1 --bands 31 --json
agent-daw mix suggest --from @r1 --target-lufs -14 --true-peak -1 --json
agent-daw mix apply @plan1 --atomic
agent-daw analyze compare --before @r1 --after current
```

Wstaw identyfikatory zwrócone w swojej sesji. `@r1` oznacza pomiar, a
`@plan1` propozycję zmian. Analiza i przygotowanie planu pozostawiają
projekt bez zmian. Przed zastosowaniem przeczytaj listę `data.moves`.
Polecenie `mix apply` wykonuje cały plan jako jedną operację. Użyj
`agent-daw undo`, żeby ją cofnąć. Plan bez ruchów nie tworzy kroku historii.
Przy współdzieleniu sesji dodaj `--epoch` i `--rev` z odpowiedzi na pomiar.

Plan domyślnie ustawia tylko tłumik sumy. Wybiera wzmocnienie na podstawie
różnicy LUFS, ogranicza je do zakresu tłumika od −96 do +12 dB i zostawia
0,02 dB zapasu względem podanego pułapu true peak. Gdy osiągnięcie celu
wymagałoby przekroczenia pułapu, pierwszeństwo ma ochrona szczytów.
Wartości w `estimated` są przewidywaniem dla liniowej zmiany wzmocnienia.
Bramkowanie LUFS może wpłynąć na wynik.

Opcja `--max-eq-change 3` pozwala dodatkowo wyciąć do 3 dB w pasmach,
w których ścieżki się maskują. Przyjmuje wartości od 0 do 6 dB, domyślnie 0.
Algorytm wybiera najwyżej jedno cięcie na ścieżkę spośród pięciu głównych
konfliktów. Pomija ścieżki zamrożone i te z wbudowanym EQ. Symuluje cięcia
przed wyznaczeniem poziomu sumy. Pozostałe propozycje w `issues[].moves`
są wskazówkami do samodzielnej oceny. Sprawdź brzmienie w odsłuchu.

## Odczyt raportu

```sh
agent-daw analyze mix --cache --max-issues 12 --compact
agent-daw analyze issues --from @r1 --severity high
agent-daw analyze masking @t1 @t2 --from @r1
agent-daw analyze reference wzorzec.wav --from @r1 --metrics loudness,spectrum,dynamics
agent-daw analyze issues --resolution bar --severity high
```

W trybie `--json` odpowiedź zawiera obiekt `data`.

| Pole | Interpretacja |
|---|---|
| `id`, `cache_hit` | Identyfikator wyniku i informacja o ponownym użyciu pomiaru |
| `master.lufs_integrated` | Głośność zintegrowana według BS.1770 z bramkowaniem |
| `master.lufs_short_term_max` | Maksimum z okien 3 s, dla krótszego nagrania z całego sygnału |
| `master.true_peak_db`, `master.peak_db` | Szczyt międzypróbkowy z interpolacji 4× w dBTP oraz szczyt próbek w dBFS |
| `master.clipped_samples` | Liczba próbek na obu kanałach o wartości bezwzględnej co najmniej 1 |
| `master.rms_db`, `master.crest_factor_db` | Poziom skuteczny oraz różnica między szczytem próbek i RMS |
| `master.correlation`, `master.low_end_correlation` | Korelacja L/R w całym paśmie i poniżej 120 Hz |
| `counts` | Liczby wszystkich problemów, problemów wysokiego priorytetu i par maskujących |

`analyze mix` pokazuje domyślnie osiem problemów i do pięciu par maskujących.
`analyze issues` pokazuje pełną listę lub wybrany poziom `high`, `medium`,
`low`. `analyze masking` przyjmuje zero, jedną lub dwie ścieżki. Pole `cut`
wskazuje ścieżkę proponowaną do korekty. Pomiary poszczególnych kanałów są
wykonywane za tłumikiem. `analyze track` zwraca m.in. częstotliwości
`bands_hz` oraz poziomy `third_octave_db` dla 31 pasm tercjowych lub
`octaves_db` dla `--bands 10`. Ciszy odpowiada poziom −144 dB.

Porównanie z plikiem odniesienia pokazuje różnicę „miks minus wzorzec”.
Widmo jest porównywane po wyrównaniu poziomów. Zestaw metryk obejmuje
`loudness`, `spectrum`, `dynamics` i `stereo`. Bez `--metrics` raport
zawiera wszystkie cztery oraz opis różnic. `analyze compare` zestawia dwa
raporty z tej samej sesji i częstotliwości próbkowania. Podaje zmianę
„po minus przed”, także gdy wcześniejsza rewizja jest już nieaktualna.

`--resolution bar` wykonuje osobny, ciągły render sumy do tymczasowego
stereofonicznego WAV 32-bit float. Potrzebuje około 23 MB na minutę przy
48 kHz. Wykrywa problemy sumy w taktach numerowanych od 1, według mapy
tempa i metrum. Mierniki rozpoczynają pracę od nowa na każdej granicy
taktu. Do kontroli całego nagrania stosuj raport `analyze mix`. W trybie
taktowym nie używaj `--from`. Cel LUFS utworu nie obowiązuje pojedynczego
taktu.

## Mastering

```sh
agent-daw master --target-lufs -14 --true-peak -1 --sample-rate 48000 --dry-run --json
agent-daw master --target-lufs -14 --true-peak -1 --sample-rate 48000
agent-daw analyze mix --sample-rate 48000
agent-daw render final.wav --sample-rate 48000 --strict
```

`master` przygotowuje zmiany na kopii projektu i mierzy dźwięk po całym
torze. Domyślne cele to −14 LUFS i −1 dBTP. Dopuszczalne zakresy wynoszą
od −40 do 0 LUFS oraz od −12 do 0 dBTP. Ustal docelową głośność zgodnie
z przeznaczeniem materiału.

1. Tłumik sumy znajduje się za efektami. Polecenie ustawia go na 0 dB
   i uwzględnia jego wcześniejszą wartość przy obliczaniu poziomu przed
   limiterem.
2. Ostatnim urządzeniem staje się wbudowany limiter z nadpróbkowaniem 4×.
   Polecenie może zmienić jego wzmocnienie wejścia, pułap i nadpróbkowanie.
   Gdy potrzebne jest tłumienie lub wzmocnienie ponad 24 dB, korzysta
   z dodatkowego urządzenia `Agent DAW master trim` przed limiterem.
   Kolejna korekta używa istniejących urządzeń.
3. Silnik wykonuje do ośmiu pomiarów próbnych. `--dry-run` pozostawia miks
   bez zmian. Pola `before`, `after`, `passes` i `target_met` pozwalają
   ocenić wynik. Zapis następuje wyłącznie przy odchyleniu do 0,2 LU,
   zachowaniu pułapu true peak oraz zerowej liczbie przesterowanych próbek.
   Całość można cofnąć jednym `undo`.

Operacja zatrzymuje się przy automatyce tłumika sumy, wielu aktywnych
wbudowanych limiterach lub aktywnym limiterze przed innymi efektami.
Dotyczy to także automatyki i modulacji zmienianych urządzeń. Odsłuchaj
transjenty i wybrzmienia po korekcie. Po eksporcie sprawdź pomiary gotowego
pliku, zwłaszcza przy zmianie częstotliwości próbkowania lub kodowaniu
stratnym.

## Aktualność pomiaru

Jeden szczegółowy przebieg Cadenzy mierzy sumę, ścieżki i magistrale.
Przed nowym przebiegiem wykonywana jest też krótka walidacja materiału
i urządzeń. Raporty i plany są zapisywane atomowo w katalogu `analysis`
wewnątrz katalogu sesji. `analyze mix --cache` może zwrócić aktualny
pomiar. Bez `--cache` wymusza nowy przebieg. Odczyt `--from @r1` korzysta
wyłącznie z podanego raportu. Pominięcie `--from` przy odczycie ścieżki
pozwala automatycznie wykonać brakujący pomiar.

Klucz obejmuje epokę, rewizję, zawartość projektu ze stanem urządzeń,
częstotliwość próbkowania, wersję analizy, cele stylu, deskryptory wtyczek
i metadane plików. Na Linuksie sprawdzane są m.in. urządzenie, i-węzeł,
rozmiar, mtime i ctime z nanosekundami, także wewnątrz pakietów VST3.
Pozwala to zauważyć podmianę pliku z przywróconym mtime. System plików
o małej rozdzielczości znaczników czasu i zewnętrzne zasoby ładowane
samodzielnie przez wtyczkę mogą ukryć zmianę. W razie wątpliwości wykonaj
świeży pomiar bez `--cache`.

W projekcie z wtyczkami zewnętrznymi `mix suggest` i `mix apply`
niezależnie renderują proponowany wynik. Pole `preview` zawiera jego
pomiary. Przesterowanie, przekroczenie pułapu, rozbieżność szczytu
większa niż 0,1 dB względem przewidywania lub poprzedniej próby oraz zmiana
głośności ponad 0,2 LU między próbami blokują operację. Kolejne uruchomienie
syntezatora z losową fazą może dać inny przebieg mimo udanych prób.
W Surge XT można włączyć `A Osc 1 Retrigger` przed pomiarem. Po zmianie
ustawień wykonaj analizę i przygotuj plan ponownie.

Kod 31 oznacza nieaktualny, brakujący lub uszkodzony raport albo plan.
Kod 20 obejmuje brak materiału, w tym ciszę przy dopasowywaniu głośności.
Kody 21 i 22 dotyczą wtyczek, a 30 oznacza m.in. niekompletny render,
niepowtarzalną próbę lub nieosiągnięty cel masteringu.

Testy modułu uruchamia `cargo test --bin agent-daw analysis::`.
