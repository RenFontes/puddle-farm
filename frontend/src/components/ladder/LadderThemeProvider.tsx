"use client";

import { createTheme, ThemeProvider } from "@mui/material/styles";
import { createContext, type ReactNode, useContext } from "react";
import type { LadderTheme } from "../../lib/site-preferences";

const gioLight = {
  palette: {
    primary: { main: "#d85f6f" },
    secondary: { main: "#1e8e5a" },
    background: { default: "#f3f8f1", paper: "#ffffff" },
    text: { primary: "#122018", secondary: "#5f7768" },
  },
};
const gioDark = {
  palette: {
    primary: { main: "#f08d9a" },
    secondary: { main: "#5ce08f" },
    background: { default: "#08120d", paper: "#10231a" },
    text: { primary: "#f4f7f0", secondary: "#a7bfad" },
  },
};
const dizzyLight = {
  palette: {
    primary: { main: "#2f6fc4" },
    secondary: { main: "#1b9fb5" },
    background: { default: "#f2f6fb", paper: "#ffffff" },
    text: { primary: "#111b2e", secondary: "#5c6f88" },
  },
};
const dizzyDark = {
  palette: {
    primary: { main: "#7bb6ff" },
    secondary: { main: "#4fd6e8" },
    background: { default: "#08111f", paper: "#0f1b2e" },
    text: { primary: "#f1f6ff", secondary: "#a7b9d1" },
  },
};

const palettes: Record<LadderTheme, typeof gioLight | typeof gioDark> = {
  "gio-light": gioLight,
  "gio-dark": gioDark,
  "dizzy-light": dizzyLight,
  "dizzy-dark": dizzyDark,
};

function createLadderTheme(preference: LadderTheme) {
  const isDark = preference.endsWith("-dark");
  const isLight = !isDark;
  const active = palettes[preference];
  return createTheme({
    defaultColorScheme: isDark ? "dark" : "light",
    colorSchemes: {
      light: isLight && active,
      dark: isDark && active,
    },
    cssVariables: {
      rootSelector: `html[data-ladder-theme="${preference}"]`,
      colorSchemeSelector: "media",
      cssVarPrefix: "ladder-mui",
      disableCssColorScheme: true,
    },
    shape: { borderRadius: 0 },
    typography: {
      fontFamily: '"Roboto", system-ui, sans-serif',
      button: { fontWeight: 700 },
    },
    components: {
      MuiButton: {
        styleOverrides: { root: { borderWidth: 2, textTransform: "none" } },
      },
      MuiTableCell: {
        styleOverrides: {
          head: { backgroundColor: "var(--solid)", color: "#ffffff" },
          root: { borderColor: "var(--line)" },
        },
      },
      MuiPaper: {
        styleOverrides: {
          root: { backgroundImage: "none", boxShadow: "none" },
        },
      },
    },
  });
}

const themes = {
  "gio-light": createLadderTheme("gio-light"),
  "gio-dark": createLadderTheme("gio-dark"),
  "dizzy-light": createLadderTheme("dizzy-light"),
  "dizzy-dark": createLadderTheme("dizzy-dark"),
};
const LadderThemeContext = createContext<LadderTheme | null>(null);

export function LadderThemeProvider({
  children,
  preference,
}: {
  children: ReactNode;
  preference: LadderTheme;
}) {
  return (
    <LadderThemeContext value={preference}>
      <ThemeProvider theme={themes[preference]} storageManager={null}>
        {children}
      </ThemeProvider>
    </LadderThemeContext>
  );
}

export function useDarkLadderTheme() {
  const preference = useContext(LadderThemeContext);
  return preference?.endsWith("-dark") ?? false;
}
