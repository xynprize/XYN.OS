# The XynOS module set shared by every host. Hosts add hardware and boot specifics only.
{
  imports = [
    ./base
    ./audio
    ./desktop
    ./security
    ./piano.nix
    ./apps
    ./look
  ];
}
