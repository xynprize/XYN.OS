module XynScore.Midi
  ( MidiError (..)
  , midiPpqn
  , formatMidiError
  , scoreToMidiFile
  , writeScoreMidi
  ) where

import Data.List (sortBy)
import Data.Ord (comparing)
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word16, Word32, Word8)
import XynScore.Eval (NoteEvent (..), ScoreEvents (..), TrackEvents (..))
import ZMidi.Core

-- | Default MIDI ticks per quarter note (1920 ticks per whole note).
midiPpqn :: Word16
midiPpqn = 480

-- | Errors that can occur when converting evaluated events into MIDI bytes.
data MidiError
  = MidiOutOfRangePitch !Text !Int
  | MidiOutOfRangeVelocity !Text !Int
  | MidiBadChannel !Text !Int
  | MidiBadProgram !Text !Int
  deriving (Show, Eq)

formatMidiError :: MidiError -> Text
formatMidiError err = case err of
  MidiOutOfRangePitch tr p ->
    "track \"" <> tr <> "\": evaluated MIDI pitch " <> T.pack (show p) <> " is outside 0..127"
  MidiOutOfRangeVelocity tr v ->
    "track \"" <> tr <> "\": evaluated velocity " <> T.pack (show v) <> " is outside 0..127"
  MidiBadChannel tr ch ->
    "track \"" <> tr <> "\": MIDI channel " <> T.pack (show ch) <> " is outside 1..16"
  MidiBadProgram tr pr ->
    "track \"" <> tr <> "\": MIDI program " <> T.pack (show pr) <> " is outside 0..127"

-- | Convert evaluated 'ScoreEvents' into a Standard MIDI File (Format 1).
scoreToMidiFile :: ScoreEvents -> Either MidiError MidiFile
scoreToMidiFile ScoreEvents{..} = do
  musTracks <- traverse buildTrack seTracks
  let tempoTrk = buildTempoTrack seTempo
      allTracks = tempoTrk : musTracks
      hdr = MidiHeader
        { hdr_format    = MF1
        , num_tracks    = fromIntegral (length allTracks)
        , time_division = TPB midiPpqn
        }
  pure (MidiFile hdr allTracks)

-- | Write 'ScoreEvents' directly to a @.mid@ file.
writeScoreMidi :: FilePath -> ScoreEvents -> IO (Either MidiError ())
writeScoreMidi path score =
  case scoreToMidiFile score of
    Left err -> pure (Left err)
    Right mf -> Right <$> writeMidi path mf

buildTempoTrack :: Int -> MidiTrack
buildTempoTrack bpm =
  let usPerQuarter :: Word32
      usPerQuarter = max 1 (60000000 `div` fromIntegral (max 1 bpm))
  in MidiTrack
       [ (0, MetaEvent (SetTempo usPerQuarter))
       , (0, MetaEvent (TimeSignature 4 2 24 8))
       , (0, MetaEvent EndOfTrack)
       ]

-- | Internal timed event prior to delta-time encoding.
data AbsMidiEv = AbsMidiEv
  { amTick  :: !Integer
  , amOrder :: !Int      -- ^ 0 = NoteOff, 1 = NoteOn (so re-articulated notes release first)
  , amPitch :: !Int
  , amEvent :: !MidiEvent
  }

buildTrack :: TrackEvents -> Either MidiError MidiTrack
buildTrack TrackEvents{..} = do
  whenErr (teChannel < 1 || teChannel > 16) (MidiBadChannel teName teChannel)
  let ch :: Word8
      ch = fromIntegral (teChannel - 1)
  progPrefix <- case teProgram of
    Nothing -> pure []
    Just pr -> do
      whenErr (pr < 0 || pr > 127) (MidiBadProgram teName pr)
      pure [(0, VoiceEvent RS_OFF (ProgramChange ch (fromIntegral pr)))]
  absEvs <- concat <$> traverse (noteToAbsEvents ch) teEvents
  let sorted = sortBy (comparing (\e -> (amTick e, amOrder e, amPitch e))) absEvs
      (lastTick, bodyMsgs) = toDeltaMsgs sorted
      endTick = max lastTick (toTicks teDuration)
      endDelta = fromIntegral (max 0 (endTick - lastTick)) :: DeltaTime
      nameMsg = (0, MetaEvent (TextEvent SEQUENCE_NAME (T.unpack teName)))
      endMsg = (endDelta, MetaEvent EndOfTrack)
  pure (MidiTrack (nameMsg : progPrefix ++ bodyMsgs ++ [endMsg]))
  where
    noteToAbsEvents ch NoteEvent{..} = do
      whenErr (nePitch < 0 || nePitch > 127) (MidiOutOfRangePitch teName nePitch)
      whenErr (neVelocity < 0 || neVelocity > 127) (MidiOutOfRangeVelocity teName neVelocity)
      let startTick = toTicks neStart
          endTick   = max startTick (toTicks (neStart + neDuration))
          pByte     = fromIntegral nePitch :: Word8
          vByte     = fromIntegral neVelocity :: Word8
      pure
        [ AbsMidiEv startTick 1 nePitch (VoiceEvent RS_OFF (NoteOn ch pByte vByte))
        , AbsMidiEv endTick   0 nePitch (VoiceEvent RS_OFF (NoteOff ch pByte 0))
        ]

    toDeltaMsgs = finish . foldl step (0, [])
      where
        step (prevT, acc) AbsMidiEv{..} =
          let dt = fromIntegral (max 0 (amTick - prevT)) :: DeltaTime
          in (amTick, (dt, amEvent) : acc)
        finish (lastT, revMsgs) = (lastT, reverse revMsgs)

    whenErr cond err = if cond then Left err else Right ()

toTicks :: Rational -> Integer
toTicks wholeNotes =
  round (wholeNotes * 4 * fromIntegral midiPpqn)
