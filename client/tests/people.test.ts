import { describe, expect, test } from "bun:test";

import { createPeople } from "../app/domain/people";
import { PACKS, translator, word } from "./words";

import type { ConsolePeople, ConsolePerson } from "../app/domain/people";

// How the screens draw an account: by the name the console's people directory answers for its key, else as an
// unknown person with the key, in every locale; and a read the directory fails is said under the words naming it.

const kim: ConsolePerson = { user: "u1", name: "Kim", organization: "Hanbit", jobTitle: "Head" };

function directory(answer: (user: string) => ConsolePerson | null | Promise<ConsolePerson | null>): ConsolePeople {
  return { search: () => [], person: answer, me: () => null };
}

function voiceIn(locale: keyof typeof PACKS, said: string[] = []) {
  const t = translator(locale);

  return { unknown: (key: string) => t("calendar.label.unknown_person", { key }), failed: (words: string) => said.push(words) };
}

async function settled(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe("an account's name", () => {
  test("a person the directory names nobody for is drawn as an unknown person with the key", async () => {
    const people = createPeople(directory((user) => (user === "u1" ? kim : null)), voiceIn("en"));

    expect(people.nameOf("u1")).toBe("Unknown person (u1)");
    await settled();
    expect(people.nameOf("u1")).toBe("Kim");
    expect(people.nameOf("u9")).toBe("Unknown person (u9)");
    await settled();
    expect(people.nameOf("u9")).toBe("Unknown person (u9)");
    expect(people.knownName("u9")).toBeNull();
  });

  test("a person with no name is drawn as an unknown person too", async () => {
    const people = createPeople(directory(() => ({ ...kim, user: "u3", name: "" })), voiceIn("en"));

    people.nameOf("u3");
    await settled();

    expect(people.nameOf("u3")).toBe("Unknown person (u3)");
  });

  test("with no directory every account is an unknown person with its key, in every locale's words", () => {
    for (const locale of Object.keys(PACKS) as (keyof typeof PACKS)[]) {
      const expected = word(PACKS[locale], "calendar.label.unknown_person")!.replace("{key}", "u9");

      expect(createPeople(null, voiceIn(locale)).nameOf("u9")).toBe(expected);
    }

    expect(createPeople(null, voiceIn("en")).nameOf("u9")).toBe("Unknown person (u9)");
  });

  test("a directory that fails to answer is said, and the account stays an unknown person", async () => {
    const said: string[] = [];
    const people = createPeople(
      directory(() => Promise.reject(new Error("down"))),
      voiceIn("en", said)
    );

    expect(people.nameOf("u9")).toBe("Unknown person (u9)");
    await settled();

    expect(said).toEqual(["calendar.error.person_failed"]);
    expect(people.nameOf("u9")).toBe("Unknown person (u9)");
  });

  test("the signed-in reader the directory fails to answer is said", async () => {
    const said: string[] = [];
    const people = createPeople({ search: () => [], person: () => null, me: () => Promise.reject(new Error("down")) }, voiceIn("en", said));

    await people.loadMe();

    expect(said).toEqual(["calendar.error.me_failed"]);
    expect(people.me.value).toBeNull();
    expect(people.meRead.value).toBe(true);
  });
});
