set -eu
e=$PWD/evidence
cd /tmp/daos3bb5
mkdir /tmp/daos3bb5-guest
cp -a . /tmp/daos3bb5-guest/
cd /tmp/daos3bb5-guest
sed -i '/^    cargoRoot =/i\    checkFlags = [ "--skip=tests::a_source_replaced_at_its_path_is_not_played_as_the_original" ];' engine/maolan/default.nix
diff -ru /tmp/daos3bb5 . > "$e/daos3bb5.diff" || test $? = 1
rc=0
nohup nice -n 10 nix --option max-jobs 2 --option cores 2 --extra-experimental-features nix-command --extra-experimental-features flakes build -L --no-link --print-out-paths .#checks.x86_64-linux.daos-smoke > "$e/daos3bb5-guest.log" 2>&1 || rc=$?
echo "$rc" > "$e/daos3bb5-guest.exit"
exit "$rc"
