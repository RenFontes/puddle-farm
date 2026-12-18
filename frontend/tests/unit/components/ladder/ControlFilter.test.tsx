import { render, screen } from "@testing-library/react";
import type { AnchorHTMLAttributes } from "react";
import { ControlFilter } from "../../../../src/components/ladder/ControlFilter";

jest.mock("../../../../src/components/AppLink", () => ({
  AppLink: ({
    href,
    children,
    ...props
  }: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }) => (
    <a href={href} {...props}>
      {children}
    </a>
  ),
}));

describe("ControlFilter", () => {
  test("renders Classic and Nexus toggle links with the selected control active", () => {
    render(<ControlFilter base="/top/SO" control="Nexus" language="en" />);

    const classic = screen.getByRole("link", {
      name: "Show Classic controls only",
    });
    const nexus = screen.getByRole("link", {
      name: "Show Nexus controls only",
    });
    expect(classic.getAttribute("href")).toBe("/top/SO?control=classic");
    expect(classic.getAttribute("aria-pressed")).toBe("false");
    expect(nexus.getAttribute("href")).toBe("/top/SO");
    expect(nexus.getAttribute("aria-pressed")).toBe("true");
    expect(
      screen.getByRole("link", { name: "Show all control types" }),
    ).toBeDefined();
  });

  test("omits the clear control when no filter is active", () => {
    render(<ControlFilter base="/top/SO" language="en" />);

    expect(
      screen
        .getByRole("link", { name: "Show Classic controls only" })
        .getAttribute("href"),
    ).toBe("/top/SO?control=classic");
    expect(
      screen.queryByRole("link", { name: "Show all control types" }),
    ).toBeNull();
  });
});
