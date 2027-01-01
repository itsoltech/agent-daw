# Odsłuch i nagrywanie z terminala

`devices` wypisuje wejścia i wyjścia audio oraz porty wejściowe MIDI. Działa
także przed utworzeniem projektu. `play` i `record` wymagają aktywnego projektu
oraz działającego wyjścia audio.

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
| `--host NAZWA` | System audio z listy `devices --hosts`. Wartość `default` wymusza wybór domyślny dla platformy. |
| `--output NAZWA`, `--input NAZWA` | Dokładne nazwy z `devices` dla wybranego systemu audio. Domyślnie urządzenia wskazane przez ten system. `--input` dotyczy nagrywania audio. |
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

## Nagrywanie z korekcją wokalu

W pustym projekcie utwórz ścieżkę i ustaw tonację podkładu. Poniższy przykład
zakłada a-moll i pierwszą ścieżkę `@t1`. Załóż słuchawki i wyłącz bezpośredni
odsłuch w interfejsie audio, jeśli słyszysz jednocześnie dwa głosy.

```sh
agent-daw track add Wokal --type audio
agent-daw vocal tune @t1 --style "Modern Pop" --key A --scale minor --live on
agent-daw record @t1 --seconds 8 --monitor
agent-daw vocal tune @t1 --live off
agent-daw play
```

`--monitor` kieruje głos przez efekty ścieżki. W pliku WAV pozostaje
oryginalne wykonanie. Ostatnie polecenie `vocal tune` przełącza korekcję
na tryb Studio do miksu. Możesz później [zmienić styl lub wyłączyć efekt](mixer.md#korekcja-wokalu-w-czasie-rzeczywistym).

## Wybór systemu audio

`agent-daw devices --hosts` pokazuje systemy audio (hosty) obsługiwane przez
daną kompilację i platformę. Oznacza host domyślny jako `(default)`, a wybrany
jako `(selected)`. Polecenie nie otwiera urządzeń. Aby sprawdzić, czy sterownik
lub serwer udostępnia urządzenia, użyj `devices --host NAZWA`.

| Platforma | Domyślny host | Opcjonalne hosty |
|---|---|---|
| Windows | WASAPI | ASIO, JACK |
| macOS | CoreAudio | JACK |
| Linux | ALSA | JACK |

W `devices`, `play` i `record` opcja `--host` ma pierwszeństwo przed zmienną
środowiskową `AGENT_DAW_AUDIO_HOST`. Bez obu ustawień Agent DAW używa hosta
domyślnego. Nazwa hosta może być zapisana małymi literami. Odtwarzacz otwiera
wejście i wyjście na tym samym hoście. Wybór hosta audio nie zmienia portów
MIDI ani renderowania offline.

```sh
agent-daw devices --hosts
agent-daw devices --host default --json
agent-daw play --host default --seconds 3 --json
```

W PowerShellu ustawienie dla całej sesji wygląda tak.

```powershell
$env:AGENT_DAW_AUDIO_HOST = 'WASAPI'
agent-daw devices --json
agent-daw record --seconds 3 --json
Remove-Item Env:AGENT_DAW_AUDIO_HOST
```

W powłoce Bash można ustawić host dla pojedynczego polecenia,
np. `AGENT_DAW_AUDIO_HOST=CoreAudio agent-daw devices` na macOS.
Jeśli nagranie jest nieme, sprawdź dostęp do mikrofonu dla terminala
lub aplikacji w ustawieniach prywatności systemu.

Wyniki `devices --json` i `devices --hosts --json` zawierają pola
`data.audio_hosts`, `data.default_audio_host` i `data.audio_host`.
Przy błędnej wartości zmiennej środowiskowej `devices --hosts` nadal zwróci
listę, ostrzeżenie i `null` w polu `data.audio_host`. Próba użycia niedostępnego
hosta w CLI zwraca kod 20. Można wtedy użyć `--host default`.

### Opcjonalne kompilacje

Domyślna kompilacja nie wymaga JACK ani ASIO SDK. Dodanie obsługi hosta
nie zmienia domyślnego wyboru.

- **JACK** wymaga kompilacji z `--features audio-jack`, biblioteki klienta
  i działającego serwera JACK. Na Ubuntu zainstaluj pakiet `libjack-jackd2-dev`
  przed kompilacją. Częstotliwość próbkowania i bufor ustaw na serwerze.
  `JACK Input` i `JACK Output` to porty klienta. Liczba kanałów podana przez
  `devices` określa limit portów, a liczba fizycznych gniazd zależy od karty.
- **ASIO** wymaga kompilacji Windows z `--features audio-asio`, narzędzi C++,
  LLVM z biblioteką libclang i ASIO SDK firmy Steinberg. Przy nagrywaniu
  wybierz sterownik interfejsu przez `--output` i pomiń opcję `--input`
  lub podaj ten sam sterownik. ASIO otwiera jeden sterownik na proces.
  Jeśli lista jest pusta, sprawdź instalację sterownika producenta i zamknij
  inne programy korzystające z interfejsu.

Przy budowaniu ASIO ustaw `CPAL_ASIO_DIR` na katalog SDK zawierający
`common` i `host`. Bez tej zmiennej `asio-sys` może automatycznie pobrać SDK.
Przed dystrybucją sprawdź warunki licencji użytej wersji SDK. W SDK 2.3.5
katalog główny trzeba też dodać do ścieżek nagłówków kompilatora i bindgen.
Przykład dla Developer PowerShell z MSVC przy instalacji w `C:\SDK\ASIOSDK`

```powershell
$env:CPAL_ASIO_DIR = 'C:\SDK\ASIOSDK'
$env:INCLUDE = "$env:CPAL_ASIO_DIR;$env:INCLUDE"
$env:BINDGEN_EXTRA_CLANG_ARGS = "-I$env:CPAL_ASIO_DIR"
cargo build --locked --features audio-asio
```

Obsługa ASIO wymaga weryfikacji na Windows z MSVC i sterownikiem sprzętowym.
Przy kompilacji z Linuksa dla `x86_64-pc-windows-gnu` z CPAL 0.18.2,
`asio-sys` 0.4.0 i SDK 2.3.4 lub 2.3.5 występuje błąd `E0080` przy sprawdzaniu
położenia pola `AsioDrivers::connID` w strukturze C++. Na tym zestawie narzędzi
użyj domyślnego WASAPI.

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
  Przy nakładaniu audio Agent DAW dzieli poprzednie klipy, zachowuje materiał
  jako nieaktywne ujęcia i włącza nowe ujęcie. Wybór wejścia i odsłuchu
  w CLI obowiązuje tylko w bieżącym poleceniu.
- Pliki WAV 32-bit float trafiają do katalogu `recordings` wewnątrz
  katalogu sesji (`--home`). Cofnięcie edycji pozostawia plik na dysku.
  Ujęcie audio musi trwać co najmniej 1 ms i mieścić się w limicie RIFF WAV
  (poniżej 4 GiB). Błąd zapisu lub utrata ramek przerywa dodawanie ujęcia.
  W katalogu nagrań może pozostać plik częściowy.
- `play --json` i `record --json` zwracają nazwę użytego hosta w polu
  `data.audio_host` oraz `data.sample_rate`, `data.output`, `data.xruns`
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
- `cargo test --lib live::` testuje odtwarzanie i nagrywanie
  przez wirtualne urządzenie Agent DAW i kolejkę MIDI. Testy obejmują pliki WAV,
  zmianę tempa, kompensację opóźnienia, zachodzące na siebie ujęcia i cofanie.
  Rzeczywiste opóźnienie i działanie sterownika wymagają próby na sprzęcie.
