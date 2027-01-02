# Electronic music

Open [Skyline, Polar Lights or Afterglow](./electronic/README.md) in Agent DAW 0.8.0 to explore editable drums, bass, leads and automation built with native devices.

# After Hours

Open [After Hours](./after_hours.cdz) directly in the desktop app. The four MIDI tracks
need no external samples. Double-click a track header to play and edit its instrument.

- Use the snare pad and **Ghost note** to hear two velocities without changing the clip.
  Edit **Wires**, **Shell** or **Damping**. The variation seed stays with the project.
- Open **Warm Keys** and solo the electric piano. Restore the layers and watch **Macro 2**
  change the electric level and bell during playback. Bypass **Gentle Tape** in the mixer
  for a dry comparison.
- Open **Phase Bass** to compare mono legato and separate attacks, then inspect the
  physical model in **Paper Harp**. Leave space between the short answers and the chords.

The optional [Rust example](./sound_design.rs) builds a fresh listening folder. Choose a
new path. It writes the two alternate projects, eight stereo 24-bit A/B files and four
portable projects with samples. Every comparison plays A for ten seconds and B for ten
seconds at matched integrated loudness. **Layers** separates attack and body and adds
a layered bass. **One-Clip** routes a single clip across four layers of a Rack.
Select **Import Rack** on a Rack and choose **Pocket-Rack** to reuse those layers
in a different project. **Close-Kit** isolates the same drum performance with a
different strike, wire response and one editable EQ. **Tape-Vinyl** and
**Vinyl-Sampler** compare the three processing modes on identical layered keys.

**Ensemble** plays the same score with Organic Drums, Room Keys, Finger Bass and Paper
Harp. Open the keyboard clip to edit the CC64 pedal lane. Mute the Studio Room bus to
remove the shared acoustics. **Ensemble-performance** compares the source MIDI with
four Pocket profiles at 88% and seed 71. **Ensemble-room** compares the same performance
with the return muted and active. **Before-Pocket** has the same instruments, pedal
and sends with the original MIDI timing, dynamics and lengths. Open its drum clip in
Humanize, choose Pocket Drums and assign the three remaining roles in
[Play together](../docs/humanize.md). Compare two amounts with one seed, then apply
the preferred performance. A single undo restores all four parts.

The recorded drum layer in Ensemble comes from AVL Drumkits Black Pearl by Glen
MacArthur, [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/). See the
[factory credits](../assets/samples/CREDITS.md) for recording edits. Retain the credits
and license when sharing these samples or adaptations.

```sh
cargo run --locked --example sound_design -- dist/Sound-Design
```

# Night Ferry

Instrumental w fis-moll, 100 BPM, metrum 4/4. [Skrypt](./night_ferry.py)
układa 34 takty przez interfejs CLI. Potrzebujesz Linuksa, Pythona 3.9+
i skompilowanego `agent-daw`. Wszystkie instrumenty i efekty są wbudowane.

Uruchom w katalogu repozytorium po przygotowaniu zależności kompilacji.

```sh
cargo build --locked --release
python3 examples/night_ferry.py --bin target/release/agent-daw --out .local/ferry
```

Wybierz nowy lub pusty katalog. Bez `--out` skrypt tworzy osobny katalog
w `.local/`. Bez `--bin` używa `target/debug/agent-daw`. Opcja `--short`
skróci utwór do dwóch taktów refrenu i wyeksportuje 16-bitowy PCM bez ditheringu.

## Co powstaje

- **Night Ferry.cdz** i **Drums.wav** tworzą przenośny projekt. Przenoś oba
  pliki razem. Skrypt syntetyzuje bębny, a pięć partii instrumentalnych
  zapisuje jako edytowalne klipy MIDI.
- **Night Ferry.wav** to stereofoniczny master 48 kHz. W pełnej wersji
  ma 24 bity i trwa 84 sekundy, w tym takt na wybrzmienie efektów.
- **stems/** zawiera sześć ścieżek i osobny powrót pogłosu Room. Wszystkie
  zaczynają się w tym samym miejscu. Ich suma daje miks przed korekcją,
  kompresorem, limiterem i tłumikiem na kanale master.
- **report.json** zawiera pomiar miksu, analizę basu z tego samego przebiegu,
  propozycję zmiany poziomu, wynik po jej zastosowaniu oraz pomiary plików.
  Celem jest −14 LUFS przy pułapie −1,2 dBTP. Skrypt nie wymusza głośności
  kosztem przekroczenia pułapu.

## Edycja

| Takty | Marker | Co słychać |
|---|---|---|
| 1–4 | Intro | Piano elektryczne, narastający pad i zapowiedź melodii |
| 5–12 | Verse | Wejście basu i bębnów, krótkie odpowiedzi syntezatora |
| 13–20 | Chorus | Pełny motyw Beacon z echem co trzy szesnastki |
| 21–24 | Break | Pauza basu, rzadsza perkusja i głośniejszy pad |
| 25–32 | Reprise | Powrót refrenu z jaśniejszym brzmieniem melodii |
| 33–34 | Coda | Kadencja i ostatni rozłożony akord |

Historia trafia do osobnej sesji w katalogu wyjściowym. Wrócisz do niej
w tej samej powłoce, ustawiając `AGENT_DAW_HOME`. Ponowne otwarcie pliku
`.cdz` tworzy nową sesję bez wcześniejszego stosu cofania.

```sh
export AGENT_DAW_HOME="$PWD/.local/ferry/.session"
target/release/agent-daw snapshot --compact
target/release/agent-daw marker list
target/release/agent-daw clip list
target/release/agent-daw history
```

W skrypcie zmień `HOOK`, by napisać nowy refren. Trzy liczby w każdej
krotce oznaczają pozycję szesnastki w takcie od zera, wysokość MIDI
i czas trwania w szesnastkach. Powtórzenie refrenu korzysta z połączonych
klipów Keys, Glass i Haze. Zmiany nut w jednym z nich słychać w obu sekcjach.
Beacon i Bass mają oddzielne klipy z różnymi zakończeniami.

## Sprawdzenie miksu

Skrypt stosuje automatyczną korektę poziomu mastera. W `report.json`
pozostawia też wskazówki dotyczące maskowania. Na przykład w pełnej wersji
stopa i bas współdzielą pasmo około 63 Hz. Aby porównać brzmienie po
delikatnych cięciach korektorem, w tej samej sesji utwórz nową propozycję.
Identyfikator `@plan2` zastąp tym, który zwróci polecenie `mix suggest`.
Jeśli propozycja jest pusta, pomiń kolejne kroki. Polecenie `undo` cofa
ostatnią zmianę sesji, a plik alternatywnego miksu pozostaje na dysku.

```sh
target/release/agent-daw mix suggest --target-lufs -14 --true-peak -1.2 --max-eq-change 1.5
target/release/agent-daw mix apply @plan2 --atomic
target/release/agent-daw render .local/ferry/alternate.wav --end 140 --bit-depth 24 --strict
target/release/agent-daw undo
```

## Test produkcji

```sh
AGENT_DAW_BIN=target/release/agent-daw python3 tests/production/test_night_ferry.py
```

[Test](../tests/production/test_night_ferry.py) sprawdza partyturę całego utworu
i renderuje krótki wariant w katalogu tymczasowym. Mierzy sygnał w obu
kanałach mastera oraz każdej ścieżki, sprawdza długość plików i cofanie zmian.
Po przeniesieniu projektu do nowej sesji wymaga identycznych próbek PCM.
Jeśli w `PATH` jest FFmpeg, test porównuje pomiary analizatora i pliku
z filtrem `ebur128=peak=true`. Dopuszcza odchylenie do 0,2 LU dla
głośności zintegrowanej i 0,3 dB dla true peak.
