# Lokalny odsłuch A/B

Potrzebujesz Pythona 3.8+, lokalnego `ffmpeg` z filtrem `loudnorm` i przeglądarki z Web Audio. Narzędzie działa bez serwera i bez sieci.

```sh
python3 tools/listening_test/build.py wersja1.wav wersja2.wav --out proba-01
python3 tools/listening_test/build.py agent.wav referencja.wav --out proba-02 --cross-daw
```

Użyj nowego katalogu dla każdej pary. W trybie `--cross-daw` pierwszy WAV musi pochodzić z Agent DAW, a drugi z innego programu. Bez tej flagi możesz porównać np. dwie interpretacje tej samej partii.

## Przygotowanie

- Wybierz ten sam fragment z wyrównanym początkiem. Sprawdź tempo, opóźnienie eksportu i ciszę przed pierwszym dźwiękiem. Przy porównywaniu jednej zmiany zachowaj resztę ustawień. Używaj materiałów, które wolno Ci udostępnić.
- Program konwertuje oba pliki do stereo 48 kHz, przycina koniec dłuższego do wspólnej liczby próbek i mierzy ten odcinek. Nie wyrównuje wejść w czasie. Potrzebuje co najmniej sekundy mierzalnego dźwięku.
- Wspólny cel wynosi −18 LUFS lub mniej, jeśli wymaga tego zapas na szczyty. Program stosuje tylko stałe wzmocnienie i ponownie mierzy EBU R128 oraz true peak. Odrzuca parę przy różnicy ponad 0,1 LU lub przekroczeniu −1 dBTP.
- Strona zawiera oba nagrania jako nieskompresowany PCM float32 bez nazw i metadanych. Minuta pary zajmuje około 61 MB. Do kilku powtórzeń wygodne są odcinki 15–30 sekund.

## Odsłuch i wynik

1. Osoba przygotowująca test przechowuje `key.json` osobno. Słuchacz i prowadzący dostają wyłącznie `test.html`. Kolejność A/B jest losowana raz przy budowaniu strony. Dla niezależnego losowania utwórz nową parę.
2. Otwórz stronę lokalnie. Na słuchawkach przełączaj A/B w tym samym miejscu, bez zmieniania głośności. Odsłuchaj obie wersje w stereo. Dodatkowo możesz sprawdzić mono lub mały głośnik. Wróć do stereo, wybierz preferencję lub remis i zatwierdź oceny. Tylko przy porównaniu programów pojawi się wtedy obowiązkowe pytanie o pochodzenie nagrania.
3. Pobierz wynik JSON przed zamknięciem lub odświeżeniem strony. Odpowiedzi pozostają w pamięci karty do jej zamknięcia. Po zebraniu ocen możesz jawnie odsłonić przypisanie, wybierając klucz w tej samej karcie po zatwierdzeniu odpowiedzi.

## Prywatne podsumowanie jednej próby

```sh
python3 tools/listening_test/score.py proba-01/key.json wynik1.json wynik2.json
```

Podaj jeden klucz i co najmniej jeden wynik z tej samej strony. Program sprawdza identyfikator próby, preferencję, całkowite oceny 1–5 i odpowiedź o pochodzeniu wymaganą tylko w trybie `--cross-daw`. Błąd w jednym pliku zatrzymuje całe podsumowanie.

JSON podaje liczbę odpowiedzi, preferencje z remisami i średnie oceny wszystkich odpowiedzi. `first` i `second` oznaczają kolejność plików WAV w poleceniu budowania. Tylko przy porównaniu programów `identification` zawiera liczbę poprawnych wskazań pierwszego pliku i ich udział od 0 do 1. Raport pomija nazwy plików i komentarze.

Organizator odpowiada za niezależność odpowiedzi i jeden głos na osobę. Program odrzuca ten sam plik podany dwukrotnie, ale liczy identyczne odpowiedzi w osobnych plikach. Przed uogólnieniem wyników zbierz niezależne oceny wielu utworów, buduj świeże losowania i zrównoważ kolejność A/B oraz B/A. Każdy klucz rozlicz osobno. Remis ani trafność bliska 50% nie dowodzą równoważności programów.

## Tryby odsłuchu

Zmiana trybu zachowuje pozycję i działa jednakowo na A i B. Stereo jest domyślne. Mono sumuje kanały jako (L + R) / 2. Mały głośnik to przybliżenie ograniczonego pasma w mono. Filtry górnoprzepustowy 250 Hz i dolnoprzepustowy 6 kHz mają Q = 1/√2. Rzeczywiste urządzenia mogą zabrzmieć inaczej. Pole `listening_modes` wyniku zawiera osobno dla A i B tryby użyte przez co najmniej 0,25 s przed zatwierdzeniem oceny.

Preferencja i rozpoznanie pochodzenia to osobne pytania. Pojedynczy odsłuch opisuje wybór tej osoby dla konkretnej pary. Nie rozstrzyga o jakości programów. Osoba znająca nagrania może je rozpoznać po samym brzmieniu.

Testy generatora i podsumowania uruchom poleceniem `python3 -B -m unittest discover -s tools/listening_test`.
