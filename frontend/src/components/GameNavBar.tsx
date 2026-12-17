import { AppBar, Container, Link, Toolbar } from "@mui/material";
import { getMessages } from "../lib/i18n";
import type { Language } from "../lib/site-preferences";

function GameNavBar({ language }: { language: Language }) {
  const messages = getMessages(language).common;
  return (
    <AppBar
      component="nav"
      position="static"
      aria-label={messages.games}
      elevation={0}
      style={{ backgroundImage: "none" }}
    >
      <Container>
        <Toolbar variant="dense" disableGutters sx={{ gap: 2 }}>
          <Link
            href="/"
            color="inherit"
            underline="none"
            sx={{ fontWeight: 700 }}
          >
            GGST
          </Link>
        </Toolbar>
      </Container>
    </AppBar>
  );
}

export default GameNavBar;
