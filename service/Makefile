PREFIX ?= $(HOME)/.local
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share
UNITDIR ?= $(DATADIR)/systemd/user
CARGO_TARGET_DIR ?= target
export CARGO_TARGET_DIR

BUS_FILE := io.github.pombadev.QShare.service

build:
	cargo build --release --locked

test:
	cargo test --workspace --locked

install:
	install -Dm755 $(CARGO_TARGET_DIR)/release/qshare $(DESTDIR)$(BINDIR)/qshare
	install -d $(DESTDIR)$(DATADIR)/dbus-1/services $(DESTDIR)$(UNITDIR)
	sed 's|@BINDIR@|$(BINDIR)|' packaging/$(BUS_FILE).in > $(DESTDIR)$(DATADIR)/dbus-1/services/$(BUS_FILE)
	sed 's|@BINDIR@|$(BINDIR)|' packaging/qshare.service.in > $(DESTDIR)$(UNITDIR)/qshare.service

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/qshare $(DESTDIR)$(DATADIR)/dbus-1/services/$(BUS_FILE) $(DESTDIR)$(UNITDIR)/qshare.service

.PHONY: build test install uninstall
