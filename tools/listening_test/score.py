#!/usr/bin/env python3
"""Aggregate blind listening responses for one organizer key."""
import argparse
import json
import os
from pathlib import Path


def unique_fields(pairs):
    data = dict(pairs)
    if len(data) != len(pairs):
        raise ValueError("Powtórzone pole JSON.")
    return data


def invalid_number(_):
    raise ValueError("Niedozwolona liczba JSON.")


def read(path, seen):
    with path.open(encoding="utf-8") as file:
        stat = os.fstat(file.fileno())
        identity = (stat.st_dev, stat.st_ino)
        if identity in seen:
            raise ValueError("Ten sam plik podano więcej niż raz.")
        seen.add(identity)
        value = json.load(file, object_pairs_hook=unique_fields, parse_constant=invalid_number)
    if not isinstance(value, dict):
        raise ValueError("Oczekiwano obiektu JSON.")
    return value


def validate(answer, trial, cross):
    if answer.get("trial") != trial:
        raise ValueError("Wynik dotyczy innej próby lub brakuje identyfikatora.")
    if answer.get("preference") not in ("A", "B", "tie"):
        raise ValueError("Oczekiwana preferencja to A, B lub tie.")
    for field in ("quality_A", "quality_B"):
        rating = answer.get(field)
        if type(rating) is not int or not 1 <= rating <= 5:
            raise ValueError(f"{field} wymaga liczby całkowitej 1–5.")
    if cross and answer.get("guess") not in ("A", "B"):
        raise ValueError("Porównanie programów wymaga odpowiedzi guess A lub B.")
    if not cross and "guess" in answer:
        raise ValueError("Nieoczekiwane pole guess dla tej próby.")


def score(key_path, paths):
    seen = set()
    key = read(key_path, seen)
    trial, cross = key.get("trial"), key.get("cross_daw")
    if not isinstance(trial, str) or not trial.strip() or type(cross) is not bool:
        raise ValueError("Nieprawidłowy identyfikator lub tryb próby w kluczu.")
    inputs = key.get("inputs")
    if not isinstance(inputs, list) or len(inputs) != 2 or not all(isinstance(x, dict) for x in inputs):
        raise ValueError("Klucz musi opisywać dokładnie dwa źródła.")
    slots = [item.get("slot") for item in inputs]
    if slots not in (["A", "B"], ["B", "A"]):
        raise ValueError("Klucz musi zawierać różne oznaczenia A i B.")
    if not paths:
        raise ValueError("Brak wyników.")

    votes = {"A": 0, "B": 0, "tie": 0}
    totals = {"A": 0, "B": 0}
    correct = 0
    for i, path in enumerate(paths, 1):
        try:
            answer = read(path, seen)
            validate(answer, trial, cross)
        except ValueError as error:
            raise ValueError(f"Wynik nr {i}. {error}") from error
        votes[answer["preference"]] += 1
        for slot in slots:
            totals[slot] += answer["quality_" + slot]
        if cross and answer["guess"] == slots[0]:
            correct += 1

    first, second = slots
    count = len(paths)
    summary = {
        "responses": count,
        "preferences": {"first": votes[first], "second": votes[second], "ties": votes["tie"]},
        "mean_ratings": {"first": totals[first] / count, "second": totals[second] / count},
    }
    if cross:
        summary["identification"] = {"correct": correct, "share": correct / count}
    return summary


def main():
    parser = argparse.ArgumentParser(description="Podsumuj odpowiedzi dla jednego klucza A/B.")
    parser.add_argument("key", type=Path)
    parser.add_argument("results", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        summary = score(args.key, args.results)
    except OSError as error:
        parser.error(f"Nie można odczytać pliku. {error.strerror}")
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
