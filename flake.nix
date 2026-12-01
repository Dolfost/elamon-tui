{
	description = "elamon-tui — a terminal client for Elamon (elamond)";

	# The same nixpkgs elamon builds with, so the dev shell and a throwaway elamond share a toolchain.
	# A flake that takes this one may make it follow its own: inputs.elamon-tui.inputs.nixpkgs.follows = "nixpkgs".
	inputs.nixpkgs.url = "github:NixOS/nixpkgs/f9a75f41be3a74eab55d3a7679d34ad6cc0da977";

	outputs = { self, nixpkgs, ... }:
		let
			systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
			each = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
			cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
			package = pkgs: pkgs.rustPlatform.buildRustPackage {
				pname = "elamon-tui";
				version = cargoToml.package.version;
				# Only what the build and its tests read: a change to the README builds nothing.
				src = pkgs.lib.fileset.toSource {
					root = ./.;
					fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./rustfmt.toml ./src ./examples ./fixtures ];
				};
				cargoLock.lockFile = ./Cargo.lock;
				meta = {
					description = "A terminal client for Elamon: watch and control a Linux computer running elamond";
					homepage = "https://github.com/Dolfost/elamon-tui";
					license = pkgs.lib.licenses.gpl3Plus;
					mainProgram = "elamon-tui";
					platforms = systems;
				};
			};
		in {
			packages = each (pkgs: rec {
				default = elamon-tui;
				elamon-tui = package pkgs;
			});

			# nix run github:Dolfost/elamon-tui
			apps = each (pkgs: rec {
				default = elamon-tui;
				elamon-tui = {
					type = "app";
					program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.elamon-tui}/bin/elamon-tui";
					meta.description = "A terminal client for Elamon";
				};
			});

			# nixpkgs.overlays = [ inputs.elamon-tui.overlays.default ]; then pkgs.elamon-tui.
			overlays.default = final: prev: { elamon-tui = package final; };

			# imports = [ inputs.elamon-tui.homeManagerModules.default ]; programs.elamon-tui.enable = true;
			# The same module serves NixOS (environment.systemPackages) through nixosModules.default.
			homeManagerModules.default = { config, lib, pkgs, ... }: {
				options.programs.elamon-tui = {
					enable = lib.mkEnableOption "elamon-tui, a terminal client for Elamon";
					package = lib.mkOption {
						type = lib.types.package;
						default = self.packages.${pkgs.stdenv.hostPlatform.system}.elamon-tui;
						defaultText = lib.literalExpression "elamon-tui.packages.\${system}.elamon-tui";
						description = "The elamon-tui package to install.";
					};
				};
				config = lib.mkIf config.programs.elamon-tui.enable { home.packages = [ config.programs.elamon-tui.package ]; };
			};
			nixosModules.default = { config, lib, pkgs, ... }: {
				options.programs.elamon-tui = {
					enable = lib.mkEnableOption "elamon-tui, a terminal client for Elamon";
					package = lib.mkOption {
						type = lib.types.package;
						default = self.packages.${pkgs.stdenv.hostPlatform.system}.elamon-tui;
						defaultText = lib.literalExpression "elamon-tui.packages.\${system}.elamon-tui";
						description = "The elamon-tui package to install.";
					};
				};
				config = lib.mkIf config.programs.elamon-tui.enable { environment.systemPackages = [ config.programs.elamon-tui.package ]; };
			};

			# nix flake check: the package (its check phase runs the tests), clippy and the formatting.
			checks = each (pkgs: {
				package = package pkgs;
				clippy = (package pkgs).overrideAttrs (old: {
					pname = "elamon-tui-clippy";
					nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.clippy ];
					buildPhase = "cargo clippy --offline --all-targets -- -D warnings";
					doCheck = false;
					installPhase = "touch $out";
				});
				fmt = pkgs.runCommand "elamon-tui-fmt" { nativeBuildInputs = [ pkgs.rustfmt ]; } ''
					cd ${(package pkgs).src}
					rustfmt --check --edition 2024 src/main.rs examples/gallery.rs
					touch $out
				'';
			});

			devShells = each (pkgs: {
				default = pkgs.mkShell {
					packages = [ pkgs.cargo pkgs.rustc pkgs.clippy pkgs.rustfmt pkgs.rust-analyzer pkgs.tmux pkgs.curl pkgs.jq ]
						++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.iproute2 ];
				};
			});
		};
}
