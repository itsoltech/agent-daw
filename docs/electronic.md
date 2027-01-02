# Muzyka elektroniczna w Agent DAW

Zbuduj takt w c-moll ze stopą, subbasem i melodią. Ten sam akord zagrasz
na dwóch ścieżkach. Na jednej wybrzmi jako szerokie tło, na drugiej
rozłożysz go na szesnastki. Na końcu usłyszysz, jak bas reaguje na ostatnie
uderzenie stopy przesunięte o ósemkę, a tło nadal pulsuje równo z siatką.

Wszystkie instrumenty i efekty w tym ćwiczeniu są wbudowane. Możesz pracować
w edytorze albo wykonywać kolejne bloki poleceń w jednej [sesji CLI](session.md).
Pozycje i długości podajemy w ćwierćnutach od zera. W metrum 4/4 takt ma
długość `4`, a szesnastka `0.25`. Zapis nuty to
[`wysokość,początek,długość,velocity`](edit.md#partia-basu-z-powtórzeniem).

## Wybór brzmienia

W **F6 → Devices → Instruments** przeciągnij **Poly Synth** pod ostatnią
ścieżkę. Otwórz menu **Preset** instrumentu albo skorzystaj z wyszukiwarki
na liście **Presets** w przeglądarce. **F7** otwiera edytor MIDI zaznaczonej
ścieżki. Na pustej ścieżce utworzy klip o długości jednego taktu.

Poly Synth ma 250 brzmień w 12 kategoriach. Po wczytaniu ustawienia
instrument dostaje jego parametry i modulatory. Pozostałe parametry wracają
do wartości domyślnych. Nuty, efekty ścieżki i ustawienia **Arp** pozostają
na miejscu. Zmianę brzmienia cofniesz przez **Ctrl+Z** (na macOS **⌘Z**).

| Kategoria | Liczba | Od czego zacząć |
|---|---:|---|
| Bass | 40 | **Anchor Sub** pod stopę, **Welded Reese** jako wyższa warstwa |
| 808 | 16 | **808 Viaduct** do długich ślizgów, **808 Wire Tap** do szybkich powtórzeń |
| Lead | 38 | **Skyline Supersaw** do melodii w dropie, **Honey Slide** do płynnego solo |
| Pluck | 24 | **Palm Mute** do krótkich akcentów, **Amber Harp** do rozłożonych akordów |
| Keys | 26 | **Piano House Chord** na słabą część miary, **Night Bus Keys** pod wokal |
| Bell | 11 | **Harbour Bell** jako odpowiedź na motyw basu |
| Pad | 25 | **Afterimage Pad** i **Horizon Pad** na długie akordy |
| Choir | 7 | **Open Gallery** na szerokie kwinty, **Choral Steps** do rytmicznych wejść |
| Strings | 10 | **Arc Lights** do narastania, **Disco String Stab** do krótkich wejść |
| Brass | 10 | **Block Party Brass** na akcenty oktawowe |
| Arp | 22 | **Orbit Arp** do szesnastek, **Bamboo Run** do nierównego rytmu |
| FX | 21 | **Runway Riser** przed zmianą sekcji, **Tunnel Impact** na jej początek |

## Stopa i subbas

Zacznij od osobnej ścieżki stopy. Później jej sygnał będzie sterował basem.
W **Drum Designer** stopę wyzwala nuta MIDI 36. Ustaw cztery uderzenia
w pozycjach `0`, `1`, `2` i `3.5`. Ostatnie wypada tuż przed końcem taktu.

```sh
agent-daw project new Latarnia --tempo 128 --meter 4/4
agent-daw track add Stopa --instrument builtin:drum_designer --preset "Electronic Pulse"
agent-daw midi clip add @t1 --length 4 \
  --note 36,0,0.25,110 --note 36,1,0.25,104 \
  --note 36,2,0.25,110 --note 36,3.5,0.25,98
agent-daw mix gain @t1 -6dB

agent-daw track add Sub --instrument builtin:poly_synth --preset "Anchor Sub"
agent-daw midi clip add @t2 --length 4 \
  --note 36,0,1.5,100 --note 43,1.25,0.5,94 \
  --note 39,2,0.75,97 --note 34,3,1,100
agent-daw fx set @i2 glide 85ms
agent-daw mix gain @t2 -8dB
agent-daw snapshot --compact
```

W pustym projekcie `@t2` to ścieżka basu, a `@i2` to jej instrument.
Przy pracy we własnej sesji sprawdzaj identyfikatory przez `snapshot --compact`.
Wyszukaj inne brzmienia tego instrumentu po kategorii i słowach z opisu.

```sh
agent-daw inspect builtin:poly_synth --presets
agent-daw tool list_presets '{"track_id":"@t2","device_id":"@i2","category":"Bass","query":"garage"}'
agent-daw inspect @i2 --params --query pitch
```

W **Anchor Sub** są włączone **Mono** i **Legato**. Gdy nuta 43 zaczyna się
jeszcze podczas nuty 36, usłyszysz przejście w górę trwające 85 ms.
Przed nutą 39 jest przerwa, więc dźwięk zacznie się od razu na nowej wysokości.

- **Mono** daje pierwszeństwo ostatnio wciśniętemu klawiszowi. Puść go,
  przytrzymując poprzedni, żeby wrócić do wcześniejszego dźwięku.
- W trybie **Mono** pokrętło **Glide** łączy nakładające się nuty.
  **Legato** pozwala je połączyć bez ponownego ataku obwiedni.
  Wyłącz **Legato**, jeśli każda nuta ma dostać własny akcent.
- Na subbasie zacznij od **Unison** 1 i **Phase** 0%. Dla mocniejszego
  uderzenia spróbuj **Pitch env** +12 i **Pitch decay** 90 ms. Jeśli stopa
  zlewa się z basem, zmniejsz pierwszy parametr do +3 lub 0.

## Melodia i szerokie tło

W **Skyline Supersaw** zacznij od pojedynczej linii. Fabrycznie na jedną
nutę przypada 16 kopii pary oscylatorów. Porównaj to brzmienie z siedmioma
kopiami. Jeśli górne dźwięki zbyt mocno falują, zmniejsz **Detune**.

```sh
agent-daw track add Motyw --instrument builtin:poly_synth --preset "Skyline Supersaw"
agent-daw midi clip add @t3 --length 4 \
  --note 72,0.5,0.5,103 --note 75,1,0.375,96 \
  --note 79,1.5,0.875,105 --note 77,2.25,0.5,93 --note 75,3,0.75,99
agent-daw mix gain @t3 -10dB
agent-daw fx set @i3 unison 7
agent-daw fx set @i3 unison_detune 32
agent-daw fx set @i3 unison_width 78
agent-daw fx set @i3 pitch_env -3
agent-daw fx set @i3 pitch_decay 140ms
```

**Pitch env** zmienia początkową wysokość obu oscylatorów o maksymalnie
48 półtonów w każdą stronę. Wartość ujemna daje podjazd od dołu, dodatnia
opadanie. **Pitch decay** (1–5000 ms) ustala czas powrotu do stroju.
Przy włączonym **Legato** przejście z 79 na 77 ominie powtórny podjazd.

Na kolejnej ścieżce przytrzymaj przez takt akord Cm7. W **Afterimage Pad**
filtr górnoprzepustowy stopniowo odsłania niższe składowe. Zmień pierwszy
oscylator na **Wavetable → Air**, skróć atak i zostaw miejsce dla subbasu.

```sh
agent-daw track add Pad --instrument builtin:poly_synth --preset "Afterimage Pad"
agent-daw midi clip add @t4 --length 4 \
  --note 48,0,4,83 --note 55,0,4,78 --note 63,0,4,81 --note 70,0,4,76
agent-daw mix gain @t4 -12dB
agent-daw fx set @i4 osc1_wave 4
agent-daw fx set @i4 osc1_table 14
agent-daw fx set @i4 osc1_position 0.5
agent-daw fx set @i4 amp_attack 290ms
agent-daw fx set @i4 filter_mode 1
agent-daw fx set @i4 filter_cutoff 210Hz
agent-daw fx set @i4 unison_width 70
agent-daw fx set @i4 drift 10
```

### Głosy, obraz stereo i filtr

Poly Synth gra do 16 nut jednocześnie. **Unison** (1–16) ustawia liczbę
kopii na każdą nutę. Przy czterech nutach i **Unison** 4 syntezator liczy
16 par oscylatorów, a po zmianie akordu jeszcze przez chwilę grają ogony
poprzednich nut. Jeśli odtwarzanie się zacina, najpierw zmniejsz **Unison**
w tle lub [nagraj partię do pliku](#resampling-i-eksport).

| Kontrolka | Działanie |
|---|---|
| **Detune** (`unison_detune`) | Rozstaw skrajnych kopii w centach. Na akordach spróbuj 12–25, na pojedynczej melodii 30–45. |
| **Width** (`unison_width`) | Szerokość stereo. 0% daje sumę mono, 100% pełny rozstaw kopii. **Mono** dotyczy liczby nut, więc nawet jednogłosowe solo może być szerokie. |
| **Phase** (`phase_spread`) | Przy 0% zachowuje stałe fazy startowe. Wyższe wartości różnicują ataki. Przy 100% fazy mogą obejmować cały okres fali. Po resecie sekwencja się powtarza. |
| **Drift** (`drift`) | Strój każdego głosu powoli się zmienia. 0% wyłącza efekt (domyślnie), 100% pozwala na odchylenia do ±10 centów. Spróbuj 10% na akordzie, a na subbasie zostaw 0%. |
| **Variation** (`variation`) | Przy każdym nowym ataku różnicuje siłę, barwę, czas ataku i wybrzmienie. Zachowuje strój i pozycje nut. Przy przejściu legato zachowuje ustawienia poprzedniego ataku. Zakres 0–100%, domyślnie 0%. |

W 67 ze 157 nowych brzmień Poly Synth działa **Variation**, **Drift** lub
oba parametry. **Mandarin Pick** ma **Variation** 24%, **Afterimage Pad**
ma fabrycznie **Drift** 12%, a **Anchor Sub** ma oba parametry na 0%.

Wybierz jeden z pięciu trybów filtra (`filter_mode`).

| Tryb | Zastosowanie |
|---|---|
| **LP** (0) | Przepuszcza dół. Obniż **Cutoff**, żeby złagodzić górę melodii. |
| **HP** (1) | Przepuszcza górę. Podnieś **Cutoff**, gdy niskie nuty akordu zagłuszają bas. |
| **BP** (2) | Przepuszcza pasmo wokół **Cutoff**. Przesuwaj je w górę przez ostatni takt przed dropem. |
| **Formant** (3) | Daje trzy rezonanse przypominające samogłoskę. Przytrzymaj dźwięk piły i przesuń środkowy rezonans pokrętłem **Cutoff**. |
| **Comb** (4) | Filtr grzebieniowy dodaje metalicznego rezonansu krótkim szarpnięciom. **Cutoff** ustala jego częstotliwość podstawową. |

Na wykresie filtra przeciągnij punkt poziomo, żeby zmienić **Cutoff**,
lub pionowo, żeby ustawić **Resonance**. Kółko myszy zmienia **Env amount**.
Przy **LP** i **HP** nachylenie wynosi 12 albo 24 dB na oktawę.
Przy **BP** te same dwa ustawienia dają 6 albo 12 dB na oktawę z każdej strony.

### Tablice fal

Dla każdego oscylatora osobno wybierz **Wavetable** (`osc1_wave` lub
`osc2_wave` równe 4). Wybierz tablicę i przeciągnij wykres w pionie.
**Shift** pozwala na dokładniejsze zmiany. **Position** od 0 do 1 płynnie
przechodzi od pierwszej do ostatniej fali w tablicy.

| Zastosowanie | Nazwy i numery `osc1_table` lub `osc2_table` |
|---|---|
| Zmiana kształtu fali i szerokości impulsu | Basic (0), PWM (1) |
| Samogłoski, ruch harmonicznych i cyfrowa barwa | Formant (2), Harmonics (3), Digital (4) |
| Nasycenie subbasu, przesuwanie fazy pił i rezonansów | Sub Drive (5), Reese (6), Growl (7), Acid (8) |
| Załamania sinusoidy, metale i szarpane struny | Wavefold (9), FM Bell (10), Pluck (11) |
| Szkliste oktawy, blacha, powietrze i filtr grzebieniowy | Glass (12), Brass (13), Air (14), Comb Saw (15) |

### Własna tablica z WAV

Obok 16 wbudowanych tablic każdy **Poly Synth** ma jedno miejsce
**Custom** (16), wspólne dla obu oscylatorów. W menu tablicy wybierz
**Import WAV…**. Wybrany oscylator przełączy się na **Custom**. Jeśli oba
oscylatory korzystają z **Custom**, ponowny import zmieni brzmienie obu.
Każdy zachowa własne pokrętło **Position**.

**Przed zmianą brzmienia zapisz własny preset.** Kolejny import zastępuje
tablicę **Custom**, a wczytanie fabrycznego presetu usuwa ją z instrumentu.

Przygotuj plik WAV mono lub stereo w formacie PCM 16, 24 lub 32 bity albo
float32. Licz długość w ramkach, czyli próbkach na kanał. Masz dwie możliwości.

- Zapisz jeden pełny okres fali o długości 64, 128, 256, 512, 1024 lub 2048
  ramek. Przy jednym okresie **Position** nie zmienia barwy.
- Połącz od 1 do 256 okresów po 2048 ramek każdy. Na przykład zapisz osiem
  kolejnych kształtów od łagodnej sinusoidy do jasnej piły w pliku o długości
  16 384 ramek. Ruch **Position** pozwoli płynnie zmieniać barwę.

Przy imporcie program łączy kanały do mono i zachowuje do 32 okresów,
w tym pierwszy i ostatni. Jeśli import zgłasza ciszę, sprawdź, czy kanały
nie znoszą się po zsumowaniu. Tablica zapisuje się w projekcie `.cdz`
oraz w presetach użytkownika. Do odtworzenia tej barwy wystarczy sam projekt.

W CLI użyj `agent-daw midi wavetable @t4 file.wav --osc 1`. Podaj ścieżkę
instrumentalną z **Poly Synth**, własny plik i numer oscylatora (1 lub 2).
To opcjonalna zmiana. Przed kolejnym ćwiczeniem wróć do **Air** przez
`agent-daw fx set @i4 osc1_table 14`.

## Rysowane LFO

Na ścieżce **Pad** rozwiń **MOD** w instrumencie, kliknij **+ LFO**
i przeciągnij uchwyt modulatora na **Position** pierwszego oscylatora.
Ten sam uchwyt przeciągnij na **Width**. Przeciągając turkusowe pierścienie
wokół pokręteł, ustaw głębokość +34% na **Position** i −22% na **Width**.
**Alt** i kliknięcie pierścienia usuwają połączenie.

Włącz **Sync**, wybierz **1 bar** i **Song**. Kliknij **Draw** na karcie
LFO. Przeciągnij po wykresie, rysując dwa wzniesienia, wyższe w pierwszej
połowie i niższe w drugiej. Zwolnij przycisk myszy, żeby zatwierdzić ruch.
Ustaw oba końce na tym samym poziomie, żeby uniknąć skoku przy powtórzeniu.
**Reset** zeruje krzywą.

**Song** wiąże fazę z pozycją utworu, **Note** zaczyna cykl przy każdym
ataku nuty, a **Free** pozwala mu biec niezależnie. Bez **Sync** szybkość
ustawisz w Hz.

Poniższe polecenie **zastępuje wszystkie modulatory** tego instrumentu.
Krzywa ma 17 całkowitych wartości od −100 do 100. Program łączy je prostymi
odcinkami. Przy `sync_beats` równym 4 na jeden odcinek wypada szesnastka.

```sh
agent-daw tool set_modulators '{
  "track_id":"@t4", "device_id":"@i4",
  "modulators":[{
    "type":"lfo", "sync_beats":4, "retrigger":"transport",
    "shape":{"drawn":[-100,-65,0,65,100,80,30,0,-15,15,50,45,20,-20,-55,-80,-100]},
    "targets":[
      {"param":"osc1_position","depth":0.34},
      {"param":"unison_width","depth":-0.22}
    ]
  }]
}'
```

Przy dodatniej głębokości **Position** rośnie od 0,16 do 0,84.
Ujemna głębokość na **Width** równocześnie zwęża obraz z 92% do 48%.
Głębokość jest częścią pełnego zakresu parametru. Przy modulacji
**Cutoff** zacznij np. od `0.01`, co przy pełnym wychyleniu daje około 200 Hz.

## Arpeggiator na ścieżce

Kategoria **Arp** zawiera barwy do szybkich figur. Rytm i kolejność nut
ustawisz osobno dla całej ścieżki instrumentalnej. Dodaj ścieżkę **Iskry**
z brzmieniem **Orbit Arp**. Wstaw akord Cm7 na cały takt.

W edytorze MIDI kliknij **Arp** obok **Humanize** albo kliknij prawym
przyciskiem nagłówek ścieżki i wybierz **Arpeggiator…**. Na zamrożonej
ścieżce najpierw cofnij zamrożenie. Wybierz **Cascade** i naciśnij **Play**.
Porównaj z **Offbeat** i **Pulse**. Gotowe wzory zastępują ustawienia
arpeggiatora. **Enable** pozwala wrócić do akordu bez utraty wzoru.

```sh
agent-daw track add Iskry --instrument builtin:poly_synth --preset "Orbit Arp"
agent-daw midi clip add @t5 --length 4 \
  --note 60,0,4,90 --note 63,0,4,80 --note 67,0,4,85 --note 70,0,4,80
agent-daw mix gain @t5 -14dB
agent-daw midi arp @t5 --on --mode up_down --rate 4 --octaves 2 --swing 12 \
  --steps 110:75,78:45,0,94:60,105:70,72:40,92:55,85:60:12
agent-daw midi arp @t5
```

| Ustawienie | Co zmienia |
|---|---|
| **Direction** | W górę (`up`), w dół (`down`), w obie strony (`up_down`), w kolejności zagrania (`as_played`) lub losowo (`random`). |
| **Rate** | `--rate` podaje liczbę kroków na ćwierćnutę. Wartości 1, 2, 3, 4, 6, 8 oznaczają kolejno 1/4, 1/8, 1/8T, 1/16, 1/16T, 1/32. T oznacza triolę. |
| **Octaves** | Zakres 1–4 oktaw włącznie z zagraną. |
| **Steps** | Wzór zawiera 1–16 kroków. W CLI jego długość wynika z liczby pozycji w `--steps`. |
| **Swing** | Opóźnia drugi krok każdej pary o 0–75% długości prostego kroku. |

Przeciągnij przez słupki na jednej z trzech zakładek. **Velocity** skaluje
siłę wejściowej nuty (0–150%, zero daje pauzę). **Gate** określa długość
nuty jako 1–100% kroku po uwzględnieniu swingu. **Transpose** przesuwa
wysokość o −24 do +24 półtonów. **Reset** przywraca wartości wybranej
zakładki. W CLI wpisuj `velocity[:gate[:transpose]]`. Domyślnie **Gate**
wynosi 70%, a **Transpose** 0.

W przykładzie rytm powtarza się co pół taktu. Trzeci krok jest pauzą,
ósmy podnosi nutę o oktawę. Kolejność nut biegnie niezależnie od rytmu.
Dla czterech nut w dwóch oktawach **Up / down** wraca do pierwszej po
14 krokach. Pauza też zajmuje swój krok.

Porównaj akord i figurę przez `agent-daw midi arp @t5 --off` i
`agent-daw midi arp @t5 --on`. Opcja `--clear` usuwa ustawienia. Eksport
MIDI zachowuje zapisane akordy. Żeby utrwalić wykonanie arpeggiatora,
wyeksportuj audio.

## Równa stopa i zmienne akcenty

Zostaw ścieżki **Stopa** i **Sub** bez zmian. Na **Iskrach** porównaj
dwa sposoby urozmaicenia kolejnych szesnastek. Pierwszy zmienia siłę
uderzeń po wygenerowaniu kroków, więc akord Cm7 pozostaje na miejscu.
Drugi różnicuje brzmienie ataków w samym syntezatorze.

```sh
agent-daw track update @t5 --velocity-variation 25
```

Posłuchaj taktu, a potem wyłącz zmianę velocity i włącz **Variation**.

```sh
agent-daw track update @t5 --velocity-variation 0
agent-daw fx set @i5 variation 25
```

Wróć do fabrycznych ataków **Orbit Arp** przez `agent-daw fx set @i5 variation 0`.
Więcej o [dynamice ścieżki](mixer.md#dynamika-podczas-odtwarzania)
znajdziesz w przewodniku po mikserze.

Na ścieżce **Motyw** otwórz **F7 → Humanize** i wybierz **Lead**.
Ustaw **Amount** na 60%, **Anchor** na 100% i **Phrasing** na 50%.
Posłuchaj, jak zmienia się akcent na najwyższej nucie 79, a wejścia
w pozycjach `1` i `3` zostają na pulsie. Dodaj **Expression** 40%,
żeby wprowadzić delikatne zmiany w trakcie dłuższych dźwięków.
Ten sam wariant sprawdzisz bez zapisywania zmian w klipie.

```sh
agent-daw --json humanize preview @c3 --profile lead --amount 0.6 \
  --anchor 1 --phrase 0.5 --expression 0.4
```

Gdy stopa dzieli klip z hi-hatem, wybierz **Club Drums** i zostaw
**Protect all kicks** włączone. Zachowasz czas każdego uderzenia stopy,
także w pozycji `3.5`. Jeśli chcesz zachować również jej siłę, zaznacz
przed otwarciem okna tylko hi-hat. Na subbasie **Sub Bass** chroni
wejścia na miarę, ale może skrócić dźwięki. Sprawdź, czy po zmianie
nadal słychać zamierzone przejścia legato. [Porównanie wykonań](humanize.md#puls-fraza-i-ekspresja)
pozwala wrócić do oryginału przed zatwierdzeniem.

## Volume Shaper i stopa

W **F6 → Devices → Effects** przeciągnij **Volume Shaper** na ścieżkę,
której głośność ma się zmieniać. Wybierz tryb zależnie od tego, co ma
wyznaczać rytm.

- Na **Sub** wybierz **Kick Lock** i w trybie **Sidechain** wskaż **Stopa**
  w menu **Key source**. Każde wykryte uderzenie wyzwala jeden przebieg
  krzywej. **Pre-fader** pozwala potem zmieniać głośność stopy w miksie
  bez zmiany poziomu na wejściu sterującym.
- Na **Pad** wybierz **Offbeat Bloom**. W trybie **Beat** krzywa powtarza
  się co ćwierćnutę, także podczas przerwy w perkusji. **Sync** ustala
  długość cyklu. W CLI `sync` równe 9 oznacza ćwierćnutę, 6 ósemkę,
  3 szesnastkę, a 12 cztery ćwierćnuty.

```sh
agent-daw fx add @t2 builtin:volume_shaper --preset "Kick Lock"
agent-daw fx sidechain @f1 @t1 --pre
agent-daw fx set @f1 depth 65
agent-daw fx set @f1 time 185ms
agent-daw fx add @t4 builtin:volume_shaper --preset "Offbeat Bloom"
agent-daw fx set @f2 sync 9
agent-daw fx set @f2 depth 72
agent-daw play
```

Posłuchaj ostatniej ćwierćnuty. W pozycji `3` cichnie tło, a w `3.5`
stopa ścisza bas. Jeśli bas wciąż gra równo, sprawdź źródło przez **Listen**
i obserwuj licznik **Trigger**. Bez podłączonego źródła **Sidechain**
przepuszcza dźwięk bez zmian. Obniż **Threshold**, jeśli cichsze uderzenia
nie osiągają progu. Między uderzeniami sygnał musi pozostać przez
8 ms co najmniej 6 dB poniżej progu. Zwiększ **Hold**, jeśli jedno uderzenie
wyzwala krzywą kilka razy. **Time** określa czas przebiegu, po którym
wraca pełny poziom.

Na wykresie **Volume curve** przeciągnij przez 17 punktów (`p0`–`p16`).
Pierwszy i ostatni są niezależne. **Depth** 100% pozwala zejść do ciszy,
50% ogranicza najgłębsze ściszenie do około 6 dB. **Shape** zaokrągla
odcinki między punktami, a **Smooth** 1–3 ms łagodzi trzaski na granicy
cyklu. Kliknij punkt prawym przyciskiem, żeby dodać automatykę.
Jeśli siła tłumienia ma zależeć od głośności stopy, użyj
[kompresora z wejściem sterującym](mixer.md#stopa-na-wejściu-sterującym).

### Ćwiczenie z producentem w F10

Naciśnij **F10** i poproś producenta o pomoc z
[ćwiczeniem P136](knowledge.md#electronic-production).

> Używam presetu Kick Lock. Dwa uderzenia stopy w odstępie 50 ms ściszają
> bas tylko raz. Jak sprawdzić licznik Trigger i ustawić Hold, żeby każde
> uderzenie wyzwalało krzywą? Wyjaśnij bez zmieniania projektu.

## Resampling i eksport

Zapisz jeden takt arpeggia do WAV i wstaw nagranie na początku drugiego
taktu. Po całym zespole usłyszysz samo arpeggio nad wybrzmiewającym
akordem. Teraz możesz ciąć i przestawiać nagranie bez zmiany nut na
ścieżce **Iskry**.

```sh
agent-daw export stems Latarnia/Partie --track @t5 --name Ruch \
  --start 0 --end 4 --no-tail --format wav --bit-depth 32
agent-daw audio import "Latarnia/Partie/Ruch - Iskry.wav" --at 4
agent-daw project save Latarnia/Latarnia.cdz
```

Stem zawiera efekty ścieżki, jej poziom i panoramę. Omija efekty sumy.
Opcja `--no-tail` kończy plik dokładnie na granicy taktu. Jeśli na końcu
słychać trzask, dodaj [krótkie wyciszenie klipu](edit.md#audio) albo zachowaj
wybrzmienie przez `--tail`.

Żeby zapisać bas z reakcją na stopę, zostaw włączoną ścieżkę **Stopa**
i wykonaj `agent-daw export stems Latarnia/Bas --track @t2`. Do pliku trafi
sam bas ze ściszeniami. **Freeze** i **Bounce** pojedynczej ścieżki pomijają
zewnętrzny sygnał sterujący.

Żeby pobrać fragment **całego miksu po efektach sumy**, użyj `print_mix`.
Poniżej nagrywasz pierwszy takt razem z perkusją. Program zapisuje plik
stereo WAV float w katalogu `Audio` projektu i wstawia go na nową,
wyciszoną ścieżkę w miejscu nagrania.
Przed jej włączeniem wycisz oryginały, żeby uniknąć podwojenia sygnału.
Przy ponownym odtwarzaniu nagranie znów przejdzie przez efekty sumy.
Cofnięcie operacji usuwa ścieżkę z projektu i zachowuje plik na dysku.

```sh
agent-daw tool print_mix '{"start_bar":1,"end_bar":1,"name":"Takt do pocięcia"}'
agent-daw project save
agent-daw render Latarnia/Miks.wav --sample-rate 48000 --bit-depth 24 \
  --tail --normalize loudness --target-lufs -14 --true-peak-db -1 --strict
```

W niezapisanym projekcie podaj w `print_mix` także `"output_dir":"Audio"`.
Przy ponownym eksporcie wybierz nową nazwę pliku lub katalogu.
Szczegóły pomiarów i formatów znajdziesz w [instrukcji eksportu](export.md).

## Trzy projekty do odsłuchu

Otwórz projekt w edytorze albo wykonaj z katalogu repozytorium
`agent-daw project open examples/electronic/skyline.cdz` i `agent-daw play`.
Przed własnymi zmianami zapisz kopię pod nową nazwą.

| Projekt | Czego posłuchać |
|---|---|
| [Skyline](../examples/electronic/skyline.cdz) · 128 BPM | Od taktu 25 posłuchaj **Skyline Lead**. Wycisz na chwilę akordy **Horizon Saws**, żeby lepiej usłyszeć podjazd do trzeciej nuty melodii. |
| [Polar Lights](../examples/electronic/polar_lights.cdz) · 90 BPM | Od taktu 17 posłuchaj wspólnie **Deep Current** i **Riptide**. Wyłącz **Riptide**, żeby oddzielić ruch górnej warstwy od podstawy basu. |
| [Afterglow](../examples/electronic/afterglow.cdz) · 126 BPM | Na przejściu z taktu 24 do 25 porównaj końcówkę **Arc Riser** z wejściem **Cinderfall** i powrotem **Kiln Kick**. |
