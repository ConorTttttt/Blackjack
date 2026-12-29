{
  description = "Blackjack on Holochain — two-DNA hApp (table + casino)";

  inputs = {
    holonix.url = "github:holochain/holonix?ref=main-0.6";
    nixpkgs.follows = "holonix/nixpkgs";
    flake-parts.follows = "holonix/flake-parts";
  };

  outputs = inputs@{ flake-parts, holonix, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = builtins.attrNames holonix.devShells;
      perSystem = { config, system, pkgs, ... }: {
        devShells.default = pkgs.mkShell {
          inputsFrom = [ holonix.devShells.${system}.default ];
          packages = (with holonix.packages.${system}; [
            holochain
            lair-keystore
            hc-scaffold
            hn-introspect
            rust
          ]) ++ (with pkgs; [
            nodejs_20
            binaryen
          ]);
          shellHook = ''
            export CARGO_TARGET_DIR="$PWD/target"
          '';
        };
      };
    };
}
