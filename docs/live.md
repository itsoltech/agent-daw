# Odsłuch i nagrywanie z terminala

`devices` wypisuje wejścia i wyjścia audio oraz porty wejściowe MIDI. Działa
także przed utworzeniem projektu. `play` i `record` korzystają z odtwarzacza
Cadenzy i wymagają aktywnego projektu oraz działającego wyjścia audio.

## Pierwsze nagranie

Na komputerze z domyślnym wejściem i wyjściem audio podłącz słuchawki.
Poniższe polecenia tworzą ścieżkę, nagrywają osiem sekund z pierwszego wejścia
i odtwarzają wynik.

```sh
agent-daw devices
agent-daw project new Szkic --tempo 120
agent-daw record --name Wokal --seconds 8 --metronome
agent-daw play
agent-daw snapshot --compact
```

Wynik `record` zawiera identyfikatory ścieżki i klipu. Kolejne ujęcie można
nagrać na tej samej ścieżce, podając identyfikator pozycyjnie lub przez
`--track`. Podmień przykładowe identyfikatory i nazwy na te z własnej sesji.

```sh
agent-daw record @t1 --at 4 --seconds 2 --channel 1
agent-daw play --at 3.5 --seconds 3
agent-daw undo
agent-daw record --name Piano --input "USB Audio" --channel 3 --stereo --seconds 12
agent-daw play --output "USB Audio" --sample-rate 48000 --buffer 256
```

| Opcja | Działanie |
|---|---|
| `--at BEAT` | Początek w ćwierćnutach od zera. Dopuszczalne są ułamki. Domyślnie 0. |
| `--seconds N` | Dodatni czas w sekundach. Wymagany dla `record`. Bez niego `play` gra do końca ostatniego klipu lub znacznika. |
| `--output NAZWA`, `--input NAZWA` | Dokładne nazwy z `devices`. Domyślnie urządzenia systemowe. `--input` dotyczy nagrywania audio. |
| `--sample-rate HZ`, `--buffer RAMKI` | Żądana częstotliwość wyjścia 8000–384000 Hz i bufor 1–65536 ramek. Sterownik może użyć ustawień domyślnych. |
| `--metronome` | Klik podczas odtwarzania lub nagrania. Plik WAV zawiera surowe wejście. |
| `--name NAZWA` | Nazwa nowej ścieżki. Bez nazwy powstaje ścieżka `Recording` lub `MIDI`. |
| `--channel N` | Pojedynczy kanał wejściowy liczony od 1. Bez tej opcji obowiązuje przypisanie ścieżki lub kanał 1. |
| `--stereo` | Nagrywa wskazany kanał oraz następny. Przykład z kanałem 3 wybiera parę 3 i 4. Silnik obsługuje maksymalnie 32 kanały wejścia. |
| `--monitor` | Włącza odsłuch wejścia audio przez efekty ścieżki na czas nagrania. Użyj słuchawek, aby uniknąć sprzężenia. |

Polecenia używają mapy tempa projektu. Początek i koniec są zaokrąglane do
siatki 960 impulsów na ćwierćnutę. `play` zatrzymuje się z dokładnością do
bufora i czasu reakcji sterownika. Aby usłyszeć wybrzmienie po ostatnim
klipie, podaj odpowiednio dłuższy czas. Silnik kompensuje zmierzone opóźnienie
wejścia i może zapisać do sekundy dodatkowych próbek po końcu ujęcia.

## Klawiatura MIDI

```sh
agent-daw devices --json
agent-daw record --midi 0 --name Keys --seconds 10 --metronome
agent-daw snapshot --compact
agent-daw play --midi 0 --track @t2 --seconds 5
agent-daw record --midi 0 --track @t2 --at 20 --seconds 8
```

`--midi` przyjmuje indeks portu od zera lub fragment nazwy bez rozróżniania
wielkości liter. Przy wielu dopasowaniach silnik używa pierwszego portu.
Nowa ścieżka MIDI otrzymuje wbudowany instrument `poly_synth`. Istniejąca
musi być ścieżką instrumentu. `play --midi` wymaga `--track` i pozwala grać
na żywo bez zapisu. `record --midi` otwiera port MIDI i wyjście audio.

Silnik tworzy nowy klip obejmujący całe takty, zachowując pozycje nut
i obsługiwanych kontrolerów względem utworu. Zdarzenia przypisane w projekcie
do sterowania parametrami trafiają do tych parametrów. Pusty przebieg MIDI
kończy się błędem bez dodawania ścieżki.

## Zapis, diagnostyka i ograniczenia

- Jedno polecenie nagrywa jedną niezamrożoną ścieżkę i kończy się po
  wyznaczonym czasie. Odtwarzanie i nagrywanie zajmują sesję do zakończenia.
  CLI nie udostępnia osobnego polecenia zatrzymania, zapętlania ani odliczania.
- Utworzenie ścieżki i zapis ujęcia stanowią jedną operację `undo`.
  Przy nakładaniu audio Cadenza dzieli poprzednie klipy, zachowuje materiał
  jako nieaktywne ujęcia i włącza nowe ujęcie. Wybór wejścia i odsłuchu
  w CLI obowiązuje tylko w bieżącym poleceniu.
- Pliki WAV 32-bit float trafiają do katalogu `recordings` wewnątrz
  katalogu sesji (`--home`). Cofnięcie edycji pozostawia plik na dysku.
  Ujęcie audio musi trwać co najmniej 1 ms i mieścić się w limicie RIFF WAV
  (poniżej 4 GiB). Błąd zapisu lub utrata ramek przerywa dodawanie ujęcia.
  W katalogu nagrań może pozostać plik częściowy.
- `--json` zwraca m.in. pola `data.sample_rate`, `data.output`, `data.xruns`
  i `data.warnings`. Nagranie zwraca także `data.track`, `data.clip`,
  `data.latency_frames` i dla audio `data.file`. Sprawdź ostrzeżenia dotyczące
  ciszy, niedostępnych wtyczek lub przerw w odtwarzaniu.
- Przy odsłuchu projektu z wtyczkami CLAP lub VST3 program uruchamia
  własną kopię w osobnym procesie. Pakiet zawiera skaner i host w pliku
  `agent-daw`. Uruchamiaj wyłącznie wtyczki z zaufanych źródeł.
- Na Linuksie dostęp do MIDI wymaga sekwencera ALSA. Gdy sekwencer jest
  niedostępny, `devices` nadal wyświetla urządzenia audio. W kontenerze może
  pojawić się wyłącznie urządzenie ALSA odrzucające wyjście i generujące
  ciszę na wejściu. Do eksportu bez karty dźwiękowej użyj `render`.
- `cargo test --bin agent-daw live::` testuje odtwarzanie i nagrywanie
  przez wirtualne urządzenie Cadenzy i kolejkę MIDI. Testy obejmują pliki WAV,
  zmianę tempa, kompensację opóźnienia, zachodzące na siebie ujęcia i cofanie.
  Rzeczywiste opóźnienie i działanie sterownika wymagają próby na sprzęcie.
