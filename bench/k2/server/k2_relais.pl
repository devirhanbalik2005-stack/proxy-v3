# Weiterleiter vor dem Modellserver der Messung K2 (AP 4.K-b, D-K5 Variante B, ADR-029).
#
#   k2_relais.pl <port> <socket-datei>
#
# Nimmt Verbindungen nur auf 127.0.0.1:<port> an und reicht jede Byte für Byte an die Socket-Datei
# weiter, auf der der Modellserver in seinem Netz ohne Verbindung lauscht. Kennt weder Schlüssel noch
# Inhalt; den Schlüssel prüft der Server. Startet und beendet k2_server.sh. Braucht nur perl-base.
use strict;
use warnings;
use IO::Select;
use IO::Socket::INET;
use IO::Socket::UNIX;
use Socket qw(IPPROTO_TCP TCP_NODELAY);

my ($port, $datei) = @ARGV;
die "Aufruf: k2_relais.pl <port> <socket-datei>\n" unless @ARGV == 2 && $port =~ /^[0-9]+$/;
$SIG{CHLD} = 'IGNORE';
$SIG{PIPE} = 'IGNORE';
my $eingang = IO::Socket::INET->new(
    LocalAddr => '127.0.0.1', LocalPort => $port, Proto => 'tcp', Listen => 16, ReuseAddr => 1
) or die "127.0.0.1:$port: $!\n";

while (1) {
    my $aussen = $eingang->accept or next;
    my $kind = fork;
    if (!defined $kind) { warn "fork: $!\n"; close $aussen; next }
    if ($kind) { close $aussen; next }

    # Kindprozess: eine Verbindung bis zu ihrem Ende
    close $eingang;
    my $innen = IO::Socket::UNIX->new(Type => SOCK_STREAM, Peer => $datei)
        or do { warn "$datei: $!\n"; exit 1 };
    setsockopt($aussen, IPPROTO_TCP, TCP_NODELAY, 1);
    my %andere = ($aussen => $innen, $innen => $aussen);
    my $offen = IO::Select->new($aussen, $innen);
    while ($offen->count) {
        for my $von ($offen->can_read) {
            my $nach = $andere{$von};
            my $n = sysread $von, my $puffer, 65536;
            if (!$n) { $offen->remove($von); shutdown $nach, 1; next }
            my $ab = 0;
            while ($ab < $n) {
                my $m = syswrite $nach, $puffer, $n - $ab, $ab;
                exit 1 unless defined $m;
                $ab += $m;
            }
        }
    }
    exit 0;
}
