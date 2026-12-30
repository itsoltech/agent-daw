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
