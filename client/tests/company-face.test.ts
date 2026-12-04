import { describe, expect, test } from "bun:test";

import { REALM_ICON } from "../app/domain/colors";
import { companyLead } from "../app/domain/company-face";

// What a company leads with where a screen shows or chooses it (`docs/design.md`, 「The console」): its picture as
// a face at the address the road makes of it, where it keeps one, and the organization's mark otherwise.

describe("companyLead", () => {
  test("a company that keeps a picture leads with its face, named by the company, at the address the road makes", () => {
    expect(companyLead({ name: "Hanbit", picture: "/units/10/picture?v=1764547200000" }, (path) => `relay/calendar${path}`)).toEqual({
      avatar: { src: "relay/calendar/units/10/picture?v=1764547200000", alt: "Hanbit" }
    });
  });

  test("a company that keeps none leads with the organization's mark", () => {
    expect(companyLead({ name: "Nuri", picture: null })).toEqual({ icon: REALM_ICON.organization });
    expect(companyLead({ name: "Nuri", picture: "" })).toEqual({ icon: REALM_ICON.organization });
    expect(companyLead({ name: "Nuri" })).toEqual({ icon: REALM_ICON.organization });
  });
});