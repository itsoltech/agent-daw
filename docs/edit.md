# Montaż audio i MIDI

Pozycje projektu liczymy od zera w ćwierćnutach. Jedna ćwierćnuta ma 960 impulsów.
Wartość `0.25` oznacza szesnastkę. W `--grid` i `--rate` można też podać
wartość rytmiczną jako ułamek całej nuty, np. `1/16` lub `1/12` dla trioli ósemkowej.

W przykładach używaj identyfikatorów ze swojego projektu. W trybie `--json`
nowy klip ma w odpowiedzi pola `data.track` i `data.clip`. Przy imporcie wielu
ścieżek MIDI te dwa pola dotyczą pierwszej z nich, a `data.tracks` zawiera
wszystkie pary. Polecenia odczytu nie zmieniają rewizji projektu.

## Partia basu z powtórzeniem

```sh
agent-daw project new Szkic --tempo 124 --meter 4/4
agent-daw track add Bas --type midi
agent-daw midi clip add @t1 --start 0 --length 16 --name Zwrotka
agent-daw midi notes add @c1 \
  --note 36,0,1,100 --note 36,2,1,96 \
  --note 43,4,1,105 --note 41,6,1,98
agent-daw midi quantize @c1 --grid 1/16 --strength 0.85
agent-daw clip duplicate @c1 --at 16 --linked
agent-daw midi notes list @c1 --offset 0 --limit 2
agent-daw midi notes set @c1 @n1 --pitch C2 --length 1.5 --velocity 107
agent-daw midi notes @c2 --bars 5:6 --fields pitch,start,duration,velocity
```

`midi clip add TRACK --length N` tworzy klip na ścieżce instrumentu.
Opcje `--start N` i `--name NAZWA` ustalają początek (domyślnie 0) i nazwę.
Już podczas tworzenia klipu można wielokrotnie podać `--note`.

Każde `--note` ma cztery pola oddzielone przecinkami.

| Pole | Znaczenie |
|---|---|
| `pitch` | Numer MIDI 0–127 lub nazwa z oktawą, np. `C4` = 60, `F#3`, `Bb2`. |
| `start` | Pozycja względem początku klipu. Początek nuty musi się zmieścić w klipie lub najdłuższej połączonej kopii. |
| `length` | Dodatnia długość w ćwierćnutach. Po zaokrągleniu musi wynosić przynajmniej jeden impuls. |
| `velocity` | Liczba całkowita 0–127. Edytor przelicza ją na zakres 0–1 używany przez silnik. |

## Odczyt i edycja nut

```text
midi notes [list] CLIP [--offset N] [--limit N] [--fields LISTA] [--bars A:B | --from N --to N]
midi notes add CLIP --note 60,0,1,100 [--note 64,0,1,88 ...]
midi notes set CLIP NOTE [--pitch P] [--start N] [--length N] [--velocity V]
midi notes remove CLIP NOTE [--id NOTE ...]
midi notes remove CLIP --all
midi transpose CLIP --semitones N [--id NOTE ...]
midi quantize CLIP [--grid 1/16] [--strength 1]
midi humanize CLIP [--timing 0.02] [--velocity 6] [--seed 0]
```

- `list` sortuje wynik według początku, wysokości i identyfikatora. Domyślne pola
  to `id,pitch,start,length,velocity`. Dostępne są też `ref` (alias `id`), `name`,
  `duration` (alias `length`), `bend`, `pressure` i `timbre`.
- `--bars 9:12` wybiera nuty zaczynające się w taktach 9–12 projektu włącznie,
  z uwzględnieniem zmian metrum. `--from` i `--to` wyznaczają początek włącznie
  i koniec wyłącznie w ćwierćnutach od początku klipu. Można podać tylko jedną granicę.
- `--offset` domyślnie wynosi 0, `--limit` wynosi 32 i przyjmuje liczby 1–1024.
  `data.notes` zawiera stronę wyników, `total` liczbę nut po filtracji, a
  `next_offset` początek kolejnej strony albo `null`. Użyj `--rev N`, aby zachować
  tę samą rewizję przy pobieraniu kolejnych stron.
- `add` zwraca `note_ids` w kolejności argumentów. Identyfikator `@n…` dotyczy
  konkretnego klipu. Połączona kopia ma własne identyfikatory tych samych nut.
  `set` (także `edit`, `update`) wymaga przynajmniej jednej zmiany. `remove`
  (także `delete`) wymaga listy identyfikatorów albo `--all`. Pierwszy identyfikator
  przy `set` i `remove` można podać przez `--id`.
- `transpose` przesuwa o całkowitą liczbę półtonów. Można ją podać pozycyjnie,
  np. `midi transpose @c1 -12`. Bez `--id` zmiana obejmuje wszystkie nuty.
  `quantize` przesuwa początki nut w kierunku najbliższego punktu siatki.
  `--strength` to ułamek przesunięcia od 0 do 1. `midi humanize` zmienia początki
  i velocity w granicach podanych odchyleń. To samo ziarno daje powtarzalne
  odchylenia dla tej samej kolejności nut.
- Osobne polecenie [`humanize`](humanize.md) przyjmuje czas w milisekundach.
  Możesz porównać dwie interpretacje zaznaczonych nut, dostosować akcenty i długości
  oraz odsłuchać obie w miksie przed zapisem.

### Ekspresja pojedynczych nut i kontrolery

```sh
agent-daw midi notes set @c1 @n1 --bend 0,0 --bend 0.25,2 \
  --pressure 0,0 --pressure 0.5,0.8 --timbre 0,0.6
agent-daw midi notes list @c1 --fields id,name,bend,pressure,timbre
agent-daw midi notes set @c1 @n1 --bend clear
agent-daw midi cc set @c1 sustain --point 0,1 --point 1.5,0
agent-daw midi cc set @c1 cc64 --merge --point 3,1 --point 3.75,0
agent-daw midi cc list @c1 cc64 --offset 0 --limit 16
agent-daw midi cc clear @c1 cc64
```

Każdy punkt ekspresji ma postać `czas,wartość`. Czas biegnie od początku nuty
(do 4096 ćwierćnut). `--bend` przyjmuje od −48 do 48 półtonów. `--pressure` i
`--timbre` przyjmują wartości od 0 do 1. Kolejne punkty łączą się liniowo.
`clear` usuwa wybraną krzywą. Odczyt pokazuje jej kształt w maksymalnie 24 punktach.

`midi cc set CLIP KONTROLER --point czas,wartość` przyjmuje czas względem **klipu**.
Każdy punkt zachowuje wartość do następnego. Domyślnie polecenie zastępuje
całą linię. `--merge` dodaje punkty i zastępuje zdarzenia w tych samych pozycjach.
Dostępne są `cc0`–`cc127`, `sustain`, `expression`, `mod_wheel`, `channel_pressure`
(zakres 0–1) i `pitch_bend` (−1 do 1). `list` stosuje takie same zasady
stronicowania jak lista nut. `clear` usuwa całą linię kontrolera.

## Klipy

```text
clip list [TRACK]
clip info CLIP
clip duplicate CLIP --at N [--track TRACK] [--linked]
clip move CLIP [--at N] [--track TRACK]
clip resize CLIP --length N
clip split CLIP --at N
clip unlink CLIP
clip rename CLIP NAZWA
clip mute CLIP
clip unmute CLIP
clip delete CLIP
```

`--at` oznacza pozycję w projekcie. `list` akceptuje też `--track TRACK`.
`move` wymaga co najmniej jednej opcji i ścieżki zgodnego rodzaju.
`resize` zmienia czas trwania klipu. Gdy po skróceniu początki nut wypadłyby
poza wszystkie powiązane kopie, polecenie zgłasza błąd.

Zwykła kopia ma własne nuty i kontrolery. `--linked` działa dla MIDI i sprawia,
że edycja nut lub kontrolerów zmienia wszystkie powiązane kopie. Można osobno
zmienić długość, przesunąć lub wyciszyć każdą kopię. `clip info` pokazuje
pozostałe kopie w `linked_clips`. `unlink` oddziela klip od grupy.

`split` zachowuje identyfikator lewej części w `source` i zwraca prawą część
w `clip`. Dzielony klip MIDI odłącza się od grupy, a nuty przecinające miejsce
cięcia kończą się w tym miejscu. W audio prawa część zaczyna się od odpowiedniej
pozycji w pliku. Punkt podziału musi leżeć między wyciszeniami. Polecenie nie
rozdziela pojedynczego ujęcia należącego do grupy.

## Audio

```sh
agent-daw audio info wokal.wav
agent-daw audio import wokal.wav --at 0
agent-daw audio import drugi.wav --track @t2 --at 16 --name Dubel --gain -3dB
agent-daw audio info @c3
agent-daw audio trim @c3 --from 0.5 --to 4
agent-daw audio fade @c3 --in 10ms --out 0.25 --curve equal-power
agent-daw audio gain @c3 -2dB
agent-daw audio stretch @c3 --ratio 1.25 --semitones -2
```

- `audio import PLIK` obsługuje m.in. WAV, AIFF, FLAC, MP3, OGG/Vorbis i M4A.
  Domyślnie tworzy ścieżkę audio od pozycji 0. Wszystkie opcje są dobrowolne.
  Projekt odwołuje się do pliku przez ścieżkę bezwzględną. `info` przyjmuje
  plik lub identyfikator klipu i pokazuje parametry źródła.
- `trim` zachowuje zakres od `--from` do `--to` względem początku klipu.
  Pominięta granica pozostaje na miejscu. Przycięcie z lewej przesuwa początek
  na osi czasu i zwiększa przesunięcie w pliku zgodnie z mapą tempa.
- `fade` wymaga `--in` lub `--out`. Podaj długość w ćwierćnutach, sekundach (`s`)
  albo milisekundach (`ms`). Wartość 0 usuwa wybrane wyciszenie. Oba muszą
  zmieścić się w klipie. Dostępne krzywe to `linear`, `equal-power`, `exponential`,
  `s-curve`. Wzmocnienie przy imporcie lub przez `gain` ma zakres −144 do +12 dB.
- `stretch` wymaga kompilacji z `--features stretch` i co najmniej jednej opcji.
  `--ratio` określa stosunek czasu wynikowego do wejściowego (0.05–20, domyślnie 1),
  `--semitones` zmianę wysokości (−48 do 48, domyślnie 0). Wybrany fragment
  trafia do nowego pliku WAV float32 w katalogu `audio` sesji. Oryginał pozostaje
  na dysku. Cofnięcie zmiany przywraca poprzednie źródło i zachowuje kopię dla
  `redo`. Limit wynosi 100 mln próbek łącznie dla wszystkich kanałów dłuższego
  z obu fragmentów. Przed rozciąganiem trzeba usunąć edycje nut audio.

## Ręczna edycja wokalu

Zaznacz klip z nagraniem jednego głosu i wybierz **Track → Edit notes…**.
Możesz też kliknąć klip prawym przyciskiem i wybrać **Edit notes…**.
Po analizie w zakładce **Notes** zobaczysz nuty i linię pokazującą, jak zmienia
się wysokość głosu. Edycje zapisują się w projekcie. Plik źródłowy pozostaje
bez zmian. W nagraniach wielogłosowych nuty akordów są tylko do odczytu.

![Przeciąganie E4 na G4 w skali a-moll. Obrys pokazuje pierwotne położenie nuty, a niebieski wiersz wskazuje cel.](vocal-notes.png)

1. Wybierz **Pitch** (`1`). W wąskim oknie znajdziesz to narzędzie na liście
   obok **Snap**. Zatrzymaj odtwarzanie i włącz **Hear**, żeby słyszeć
   przeciąganą nutę.
2. Przeciągnij nutę pionowo. Podpowiedź pokazuje wysokość przed zmianą i po niej
   oraz różnicę w centach. **Snap** przyciąga do dźwięków wybranej skali.
   Możesz użyć wykrytej tonacji, wybrać własną lub ustawić **Chromatic**,
   żeby mieć dostęp do każdego półtonu. Przytrzymanie `Alt` odwraca działanie
   **Snap** na czas przeciągania.
3. Aby zmienić tylko końcówkę długiej nuty, kliknij ją dwukrotnie w miejscu
   podziału, ponad 20 ms od obu końców. Przeciągnij drugą część, np. z A3 na C4.
   Dwuklik na wspólnej granicy połączy części z zachowaniem ustawień lewej
   części, w tym jej przesunięcia wysokości.

Przy włączonym **Snap** klawisze `↑` i `↓` przesuwają zaznaczone nuty
o stopień skali, a z `Shift` o oktawę. `Esc` anuluje przeciąganie.
Każdy zakończony ruch można cofnąć osobno (`Ctrl+Z` lub `⌘Z`).

Do ręcznej edycji wystarczy **Notes**. Jeśli chcesz też korygować ścieżkę
automatycznie, **Use key in Vocal Tune** przenosi tonację do efektu,
o ile obsługuje on wybraną skalę. Ręczne poprawki pozostają w klipie.

## Edycja wokalu przez agenta

Zostaw **Notes** otwarte i zaznacz jedną nutę lub kilka. Czat odczytuje
bieżące zaznaczenie przy każdej prośbie. Możesz napisać na przykład
„Podnieś zaznaczone nuty o jeden stopień skali”, „Przesuń drugą nutę
o 20 ms w lewo” albo „Zmień tylko ostatnią ćwiartkę zaznaczonej nuty na G4”.
Każdą prośbę można cofnąć jednym krokiem. Zmiana melodii nie wymaga
włączenia efektu na ścieżce ani wysyłania nagrania do modelu.

Zewnętrzny agent korzysta z tych samych operacji przez `daw_command`.
Odczytaj identyfikator klipu z `daw_snapshot`. Jeśli nuty nie zostały
jeszcze wykryte, wywołaj `vocal detect`. Przykład dla klipu `@c1`
zmienia drugą połowę ósmej nuty i odczytuje wynik.

```sh
agent-daw vocal detect @c1
agent-daw vocal notes @c1
agent-daw vocal move @c1 '{"notes":[8],"from_pct":50,"pitch":"C4","blend_ms":40}'
agent-daw vocal notes @c1
```

W MCP przekaż JSON jako pojedynczy element `argv`. Do edycji dołącz
aktualne `epoch` i `rev`. Możesz też przekazać w obiekcie operacji
`notes_version` z ostatniego odczytu, aby odrzucić ruch po zmianie nut.
Po cięciu, scaleniu lub ponownej analizie odczytaj numery ponownie.

| Operacja CLI | Narzędzie wbudowanego agenta | Zastosowanie |
|---|---|---|
| `vocal detect` | `detect_audio_notes` | Wykrywa nuty i zachowuje rozpoznane wcześniejsze edycje. |
| `vocal analyze` | `analyze_vocal` | Ocenia tonację i odchylenia intonacji. |
| `vocal notes` | `get_audio_notes` | Pokazuje numery od 1, pozycje w utworze i aktualne wysokości. |
| `vocal move` | `move_audio_notes` | Przesuwa nuty lub wydzieloną część jednej nuty. |
| `vocal edit` | `edit_audio_notes` | Zmienia wysokość w centach, wibrato, dryf, formant, głośność i przejścia. |
| `vocal split` i `vocal merge` | `split_audio_note` i `merge_audio_notes` | Dzieli nutę na wskazanym bicie utworu lub łączy ją z następną. |
| `vocal correct` | `tune_audio_notes` | Koryguje wybrane nuty lub cały klip według tonacji albo melodii MIDI. |
| `vocal tune` | `set_vocal_tune` | Ustawia [automatyczną korekcję ścieżki](mixer.md#korekcja-wokalu-w-czasie-rzeczywistym). |

W `vocal move` podaj numery w `notes` i wybierz `pitch` dla konkretnego
dźwięku, `semitones` dla dokładnego przesunięcia o podaną liczbę półtonów
lub `steps` z `key` dla stopni skali. Dodatnie `time_ms` opóźnia nuty,
ujemne je przyspiesza. `from_pct` i `to_pct` odnoszą się do słyszalnej
części jednej nuty. Jeśli cięcie pozostawiłoby fragment o długości do 20 ms
lub zmiana czasu naruszałaby kolejność nut, cała operacja zostanie odrzucona.

## Pliki MIDI

```text
midi import PLIK.mid [--at N] [--track TRACK | --split-by-channel] [--notes-only]
midi export PLIK.mid [--track TRACK | --clip CLIP] [--mpe] [--force]
export midi PLIK.midi [--track TRACK | --clip CLIP] [--mpe] [--force]
```

Import obsługuje SMF typu 0 i 1 z podziałem czasu na impulsy ćwierćnuty.
Domyślnie tworzy ścieżki instrumentów. `--split-by-channel` rozdziela również
kanały, a `--track` łączy nuty w jednym klipie na istniejącej ścieżce.
`--at` przesuwa początek klipów. **Import domyślnie wprowadza również tempo,
metrum i znaczniki na oryginalnych pozycjach pliku**, nawet przy `--track`.
`--notes-only` pomija te zmiany i zachowuje nuty oraz ich kontrolery.

Eksport zapisuje MIDI wszystkich aktywnych klipów instrumentów, jednej ścieżki
lub wybranego klipu od pozycji 0. Podaj rozszerzenie `.mid` albo `.midi`.
`--force` zezwala na zastąpienie istniejącego pliku. Sprawdź `warnings`, zwłaszcza
przy nutach z indywidualnymi krzywymi. `--mpe` wymaga jednej ścieżki lub klipu
i przenosi ekspresję poszczególnych nut. Przy ponad 15 jednoczesnych nutach
mogą współdzielić kanały. Ten tryb pomija zwykłe linie kontrolerów klipu.

## Akordy, rytm i skale

```sh
agent-daw track add Piano --type midi
agent-daw compose chords @t3 "Am7 Dm9 G13 Cmaj7" --at 0 --beats 4 --voicing drop2
agent-daw compose chords @t3 "vi ii V I" --key "C major" --at 16 \
  --durations 2,2,2,2 --pattern arpeggio-up --rate 1/8 --repeat 2 --no-bass
agent-daw track add Bębny --instrument builtin:drum_machine
agent-daw compose pattern @t4 --at 0 --bars 4 --steps-per-beat 4 --swing 0.15 \
  --lane "kick=X... x... X... x..." --lane "snare=.... X... .... X..." \
  --lane "closed_hat=xoxo"
agent-daw compose scale "A minor"
agent-daw compose snap @c1 "A minor"
```

- `compose chords TRACK PROGRESJA` przyjmuje symbole akordów, a po użyciu
  `--key` stopnie zapisane cyframi rzymskimi. Progresję można też przekazać
  przez `--progression`. Domyślnie akord trwa 4 ćwierćnuty. `--beats N` ustawia
  wspólną długość, `--durations` jedną długość na akord.
- `--voicing` przyjmuje `close` (domyślnie), `open`, `drop2`, `drop3`, `shell`
  albo `rootless`. Dodatkowe opcje to `--center C4`, `--velocity 102`,
  `--bass-octave 2` (od −1 do 9) lub `--no-bass` i `--repeat 1`.
- `--pattern` przyjmuje `sustain` (domyślnie), `strum`, `pulse`,
  `arpeggio-up`, `arpeggio-down` albo `arpeggio-updown`. `--rate` reguluje
  odstęp w `pulse` (domyślnie 0.5 ćwierćnuty) i arpeggiach (0.25).
  Minimum to 0.01 ćwierćnuty. Maksimum na polecenie wynosi 16 384 akordy
  z powtórzeniami i 65 536 kroków rytmicznych.
- `compose pattern TRACK` (alias `compose drums`) wymaga przynajmniej jednego
  `--lane NAZWA=WZÓR`. Podaj nazwę perkusyjną, nazwę nuty lub numer MIDI.
  `X` oznacza akcent, `x` zwykłe uderzenie, `o` ciche uderzenie, `.` lub `-` pauzę.
  Spacje i `|` ułatwiają grupowanie. Każdy wzór zapętla się na czas zadanej
  liczby taktów zgodnie z metrum projektu. Domyślnie `--bars 1 --steps-per-beat 4
  --swing 0`. Swing 0–1 opóźnia co drugi krok maksymalnie o połowę kroku.
  Dozwolone jest 1–960 kroków na ćwierćnutę i łącznie do 262 144 kroków.
- Oba generatory tworzą edytowalny klip w pozycji `--at N` (alias `--start N`,
  domyślnie 0). `compose scale SKALA` pokazuje dźwięki skali.
  `compose snap CLIP SKALA` przesuwa nuty klipu do najbliższych dźwięków skali.
